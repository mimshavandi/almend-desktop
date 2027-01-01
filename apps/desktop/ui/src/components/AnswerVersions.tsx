// The arrows under an answer that has more than one version (a Retry kept the one before it):
// "‹ 2 of 3 ›". The model each version came from is the label beside them, which moves with it.

import { ChevronLeft, ChevronRight } from "lucide-react";
import { useEffect, useRef } from "react";
import type { Id, MessageVersions } from "../ipc/types";
import { useT } from "../messages/useT";
import { ICON } from "./primitives";
import { Action } from "./UserMessage";

export function AnswerVersions({
  versions,
  busy,
  modelName,
  focus,
  onFocused,
  onChoose,
}: {
  versions: MessageVersions;
  /** An answer is being written in this chat: the arrows wait. */
  busy: boolean;
  /** The model of the version shown: it is part of the group's name. */
  modelName?: string | undefined;
  /** Moves focus to this arrow once shown (after a switch); `onFocused` says it's done. */
  focus?: "previous" | "next" | undefined;
  onFocused?: () => void;
  /** Shows another version; `via` is the arrow used, for focus. */
  onChoose: (id: Id, via: "previous" | "next") => void;
}) {
  const t = useT("chat");
  const previousRef = useRef<HTMLButtonElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (focus === undefined) return;
    // An arrow that can't be used now stays focusable, so focus follows the one pressed.
    (focus === "previous" ? previousRef : nextRef).current?.focus();
    onFocused?.();
  }, [focus, onFocused]);
  const v = versions;
  return (
    <span className="msg-versions" role="group" aria-label={modelName === undefined ? t("answer-versions-label") : t("answer-versions-label-from", { model: modelName })}>
      <Action
        ref={previousRef}
        label={t("answer-version-previous")}
        unavailable={v.previous === null || busy}
        why={busy ? t("arrows-busy") : undefined}
        onClick={() => v.previous !== null && onChoose(v.previous, "previous")}
      >
        <ChevronLeft {...ICON} aria-hidden="true" />
      </Action>
      <span className="msg-versions-count">
        {t("version-place", { index: t.num(v.index), count: t.num(v.count) })}
      </span>
      <Action
        ref={nextRef}
        label={t("answer-version-next")}
        unavailable={v.next === null || busy}
        why={busy ? t("arrows-busy") : undefined}
        onClick={() => v.next !== null && onChoose(v.next, "next")}
      >
        <ChevronRight {...ICON} aria-hidden="true" />
      </Action>
    </span>
  );
}
