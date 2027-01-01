import { Ban, FilePlus } from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";
import type { Api } from "../ipc/commands";
import type { FileDrag } from "../ipc/types";
import { useT } from "../messages/useT";

/**
 * Files dragged onto the window (#2053; design: ChatFileDrop). The app takes the drop and tells
 * where the pointer is; the whole chat pane is the target. Over the chat the overlay invites the
 * drop; anywhere else (the artifacts pane, the sidebar) it goes quiet and points to the chat, and
 * a drop there attaches nothing. When the chat can't take files it says why and a drop does
 * nothing. The overlay is for the pointer only (`aria-hidden`): the + button is the way in by
 * keyboard, and what a drop did is read out in the composer's status.
 */
export function FileDropOverlay({
  watch,
  target,
  blocked,
  onDrop,
  onRelease,
}: {
  watch: Api["watchFileDrags"];
  /** The chat pane: a drop inside it attaches. */
  target: RefObject<HTMLElement | null>;
  /** Why the chat can't take files now (incognito, no model, files being added); null if it can. */
  blocked: string | null;
  onDrop: (token: number) => void;
  /** A drop that won't be attached: its paths are let go at once. */
  onRelease: (token: number) => void;
}) {
  const t = useT("chat");
  const [over, setOver] = useState<"chat" | "elsewhere" | null>(null);
  // Read by the subscription, which outlives renders.
  const now = useRef({ blocked, onDrop, onRelease });
  now.current = { blocked, onDrop, onRelease };

  useEffect(() => {
    let live = true;
    const onChat = (x: number, y: number) => {
      const el = document.elementFromPoint(x, y);
      return el !== null && target.current?.contains(el) === true;
    };
    const follow = (d: FileDrag) => {
      if (!live) return;
      if (d.kind === "leave") {
        setOver(null);
      } else if (d.kind === "drop") {
        setOver(null);
        if (onChat(d.x, d.y) && now.current.blocked === null) now.current.onDrop(d.token);
        else now.current.onRelease(d.token);
      } else {
        setOver(onChat(d.x, d.y) ? "chat" : "elsewhere");
      }
    };
    void watch(follow).catch(() => undefined);
    return () => {
      live = false;
    };
  }, [watch, target]);

  if (over === null) return null;
  const quiet = blocked !== null || over === "elsewhere";
  return (
    <div className={quiet ? "file-drop is-quiet" : "file-drop"} aria-hidden="true" data-testid="file-drop">
      {blocked !== null ? (
        <>
          <Ban className="file-drop-icon" width={24} height={24} strokeWidth={1.5} />
          <span className="file-drop-sub">{blocked}</span>
        </>
      ) : over === "chat" ? (
        <>
          <FilePlus className="file-drop-icon" width={24} height={24} strokeWidth={1.5} />
          <span className="file-drop-title">{t("drop-title")}</span>
          <span className="file-drop-sub">{t("drop-kinds")}</span>
        </>
      ) : (
        <>
          <FilePlus className="file-drop-icon" width={24} height={24} strokeWidth={1.5} />
          <span className="file-drop-title">{t("drop-elsewhere")}</span>
        </>
      )}
    </div>
  );
}
