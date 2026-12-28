// A message the person sent (design: UserMessageActions). Hover or focus shows the time, Copy
// and Edit under the bubble; the last one always shows them. Edit turns the bubble into a text
// field; with message versions on, Send makes a new version and the arrows switch between them.

import * as RTooltip from "@radix-ui/react-tooltip";
import { ChevronLeft, ChevronRight, Copy, Pencil } from "lucide-react";
import { forwardRef, useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { BehindDevice, ChatVersions, Id, StoredMessage } from "../ipc/types";
import { Button, ICON, IconButton, InlineMessage } from "./primitives";
import { useToast } from "./toast";

// English only for now, like the rest of the chat (a known gap).
const TIME = new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit" });
const FULL = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "long",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

/** "19 December 2026, 14:02". */
export function fullTime(ms: number): string {
  const parts = FULL.formatToParts(new Date(ms));
  const get = (t: Intl.DateTimeFormatPartTypes) => parts.find((p) => p.type === t)?.value ?? "";
  return `${get("day")} ${get("month")} ${get("year")}, ${get("hour")}:${get("minute")}`;
}

/** "A and B", "A, B and C". */
export function andList(names: string[]): string {
  if (names.length <= 1) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** The line under the edit field while versions are off because devices are out of date. */
export function behindText(behind: BehindDevice[]): string {
  const [first, ...rest] = behind;
  if (first === undefined) return "";
  if (rest.length === 0) return `Versions turn on once ${first.name} is updated.`;
  const others = rest.length === 1 ? "1 other device" : `${rest.length} other devices`;
  return `Versions turn on once ${first.name} and ${others} are updated.`;
}

/** The most device names the fork tooltip lists; the rest are counted. */
const FORK_NAMES = 3;

/** The tooltip of "Continued on two devices". */
export function forkText(devices: string[]): string {
  const shown = devices.length > FORK_NAMES ? [...devices.slice(0, FORK_NAMES), `${devices.length - FORK_NAMES} more`] : devices;
  return `This chat was continued on ${andList(shown)} at the same time. ${devices.length > 2 ? "All" : "Both"} are kept.`;
}

/** Why the arrows can't be used while an answer is written (wording waits for the owner). */
export const ARROWS_BUSY = "Available when the answer finishes";

/**
 * An icon button that can be unavailable and stay focusable (aria-disabled), so focus isn't
 * dropped and its tooltip can say why.
 */
export const Action = forwardRef<
  HTMLButtonElement,
  {
    label: string;
    /** It can't be used now. */
    unavailable?: boolean;
    /** Why, shown instead of the label while it is unavailable. */
    why?: string | undefined;
    onClick: () => void;
    children: ReactNode;
  }
>(function Action({ label, unavailable = false, why, onClick, children }, ref) {
  // One button whether or not it can be used, so a change doesn't remount it and drop focus.
  return (
    <RTooltip.Root>
      <RTooltip.Trigger asChild>
        <button
          ref={ref}
          type="button"
          aria-label={label}
          aria-disabled={unavailable ? "true" : undefined}
          aria-description={unavailable ? why : undefined}
          className={`dn-iconbtn dn-iconbtn-sm${unavailable ? " is-unavailable" : ""}`}
          onClick={unavailable ? undefined : onClick}
        >
          {children}
        </button>
      </RTooltip.Trigger>
      <RTooltip.Portal>
        <RTooltip.Content className="dn-tooltip" sideOffset={6}>
          {unavailable ? (why ?? label) : label}
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
});

/** Where focus goes when a message is shown: after Send, its Edit; after a switch, the arrow used. */
export type MessageFocus = "edit" | "previous" | "next";

export function UserMessage({
  m,
  text,
  pinned,
  busy,
  versions,
  fork,
  onEdit,
  onChoose,
  onRemoveDevice,
  onManageDevices,
  focus,
  onFocused,
  onEditStart,
}: {
  /** Moves focus to this control once shown; `onFocused` says it's done. */
  focus?: MessageFocus | undefined;
  onFocused?: () => void;
  /** Edit was opened: versions are read again, so the hint is current. */
  onEditStart?: () => void;
  m: StoredMessage;
  text: string;
  /** The last message the person sent: its actions are always shown. */
  pinned: boolean;
  /** An answer is being written in this chat. */
  busy: boolean;
  versions: ChatVersions | null;
  /** The devices this message was continued on at the same time, if it was. */
  fork?: string[] | undefined;
  /** Sends the edit; resolves to null once it started, or to why it couldn't be saved. */
  onEdit: (text: string) => Promise<string | null>;
  /** Shows another version; `via` is the arrow used, for focus. */
  onChoose: (id: Id, via: "previous" | "next") => void;
  onRemoveDevice: (d: BehindDevice) => void;
  onManageDevices: () => void;
}) {
  const toast = useToast();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(text);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const editRef = useRef<HTMLButtonElement>(null);
  const previousRef = useRef<HTMLButtonElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  // After Cancel or Esc, focus goes back to Edit.
  const [backToEdit, setBackToEdit] = useState(false);
  const hintId = useId();

  useEffect(() => {
    if (!editing && backToEdit) {
      editRef.current?.focus();
      setBackToEdit(false);
    }
  }, [editing, backToEdit]);

  useEffect(() => {
    if (focus === undefined || editing) return;
    const target = focus === "edit" ? editRef : focus === "previous" ? previousRef : nextRef;
    (target.current ?? editRef.current)?.focus();
    onFocused?.();
  }, [focus, editing, onFocused]);

  useEffect(() => {
    if (editing) {
      const el = field.current;
      el?.focus();
      el?.setSelectionRange(el.value.length, el.value.length);
    }
  }, [editing]);

  const on = versions?.on === true;
  const v = on ? m.versions : undefined;
  const max = versions?.max ?? 20;
  const full = v !== undefined && v.count >= max;
  const editWhy = busy
    ? "Wait for the answer to finish"
    : full
      ? `This message has ${max} versions, the most it can keep. Edit an earlier one, or start a new chat.`
      : undefined;

  const cancel = () => {
    setEditing(false);
    setDraft(text);
    setError(null);
    setBackToEdit(true);
  };
  const send = async () => {
    if (saving || draft.trim() === "") return;
    // Nothing changed: nothing to send.
    if (draft === text) return cancel();
    setSaving(true);
    setError(null);
    const why = await onEdit(draft);
    setSaving(false);
    if (why === null) setEditing(false);
    else setError(`Couldn't save the edit. ${why}`);
  };
  const keys = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      cancel();
    } else if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      void send();
    }
  };

  if (editing) {
    const behind = on ? [] : (versions?.behind ?? []);
    const first = behind[0];
    return (
      <article className="msg msg-user msg-user-editing" aria-label="You" data-testid="message-user" data-message-id={m.id}>
        <div className="msg-edit">
          <textarea
            ref={field}
            aria-label="Edit message"
            aria-describedby={hintId}
            value={draft}
            rows={Math.min(8, Math.max(2, draft.split("\n").length))}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={keys}
          />
          <div className="msg-edit-bar">
            <div className="msg-edit-hint" id={hintId}>
              <span>
                {on
                  ? `The answers after this message stay in version ${v?.index ?? 1}.`
                  : "Everything after this message will be replaced."}
              </span>
              {first !== undefined && (
                <span className="msg-edit-behind">
                  {behindText(behind)}{" "}
                  {behind.length === 1 ? (
                    first.removable && (
                      <Button variant="ghost" size="sm" onClick={() => onRemoveDevice(first)}>
                        Remove {first.name}…
                      </Button>
                    )
                  ) : (
                    <Button variant="ghost" size="sm" onClick={onManageDevices}>
                      Manage devices…
                    </Button>
                  )}
                </span>
              )}
            </div>
            <div className="msg-edit-actions">
              <Button size="sm" onClick={cancel}>
                Cancel
              </Button>
              <Button variant="primary" size="sm" loading={saving} disabled={draft.trim() === ""} onClick={() => void send()}>
                Send
              </Button>
            </div>
          </div>
        </div>
        {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      </article>
    );
  }

  return (
    <article
      className={`msg msg-user${pinned ? " is-pinned" : ""}`}
      aria-label="You"
      data-testid="message-user"
      data-message-id={m.id}
    >
      <div className="bubble">{text}</div>
      <footer className="msg-user-actions">
        {v !== undefined && v.count > 1 && (
          <span className="msg-versions">
            <Action
              ref={previousRef}
              label="Previous version"
              unavailable={v.previous === null || busy}
              why={busy ? ARROWS_BUSY : undefined}
              onClick={() => v.previous !== null && onChoose(v.previous, "previous")}
            >
              <ChevronLeft {...ICON} aria-hidden="true" />
            </Action>
            <span className="msg-versions-count">
              {v.index} of {v.count}
            </span>
            <Action
              ref={nextRef}
              label="Next version"
              unavailable={v.next === null || busy}
              why={busy ? ARROWS_BUSY : undefined}
              onClick={() => v.next !== null && onChoose(v.next, "next")}
            >
              <ChevronRight {...ICON} aria-hidden="true" />
            </Action>
            {fork !== undefined && (
              <RTooltip.Root>
                <RTooltip.Trigger asChild>
                  <span className="msg-fork" tabIndex={0} aria-description={forkText(fork)}>
                    Continued on two devices
                  </span>
                </RTooltip.Trigger>
                <RTooltip.Portal>
                  <RTooltip.Content className="dn-tooltip" sideOffset={6}>
                    {forkText(fork)}
                  </RTooltip.Content>
                </RTooltip.Portal>
              </RTooltip.Root>
            )}
          </span>
        )}
        <RTooltip.Root>
          <RTooltip.Trigger asChild>
            <time className="msg-time" dateTime={new Date(m.created_at).toISOString()} tabIndex={0}>
              {TIME.format(new Date(m.created_at))}
            </time>
          </RTooltip.Trigger>
          <RTooltip.Portal>
            <RTooltip.Content className="dn-tooltip" sideOffset={6}>
              {fullTime(m.created_at)}
            </RTooltip.Content>
          </RTooltip.Portal>
        </RTooltip.Root>
        <IconButton
          size="sm"
          label="Copy message"
          onClick={() => {
            const copied = navigator.clipboard?.writeText(text) ?? Promise.reject(new Error("no clipboard"));
            void copied.then(
              () => toast({ tone: "success", title: "Message copied" }),
              () => toast({ tone: "error", title: "Couldn't copy the message" }),
            );
          }}
        >
          <Copy {...ICON} aria-hidden="true" />
        </IconButton>
        <Action
          ref={editRef}
          label="Edit message"
          unavailable={editWhy !== undefined}
          why={editWhy}
          onClick={() => {
            setDraft(text);
            setEditing(true);
            onEditStart?.();
          }}
        >
          <Pencil {...ICON} aria-hidden="true" />
        </Action>
      </footer>
    </article>
  );
}
