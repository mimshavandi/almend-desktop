import { useRef, type MouseEvent } from "react";

/** The attribute Tauri's own drag script looks for; bare or "true" means: only this element. */
const DRAG_REGION = "data-tauri-drag-region";

function onDragRegion(e: MouseEvent): boolean {
  const el = e.target;
  if (!(el instanceof HTMLElement)) return false;
  const attr = el.getAttribute(DRAG_REGION);
  return attr === "" || attr === "true";
}

/**
 * Double-click on the title bar's own surface (not its buttons), macOS only (#1046): runs
 * `onDoubleClick`, which does what System Settings says (zoom, minimise or nothing).
 *
 * Tauri's drag script would also react to this double-click, but it can only zoom, so the
 * mouse-up that ends it is stopped here, before it reaches the script's listener on the
 * document. Like the script (and the system), it counts only when the mouse didn't move
 * between the two presses, so a drag that starts with a second press isn't a double-click.
 */
export function useTitlebarDoubleClick(enabled: boolean, onDoubleClick: () => void) {
  const pressedAt = useRef<[number, number] | null>(null);
  if (!enabled) return {};
  return {
    onMouseDown(e: MouseEvent) {
      pressedAt.current = e.button === 0 && e.detail === 2 && onDragRegion(e) ? [e.clientX, e.clientY] : null;
    },
    onMouseUp(e: MouseEvent) {
      if (e.button !== 0 || e.detail !== 2 || !onDragRegion(e)) return;
      e.stopPropagation();
      const at = pressedAt.current;
      pressedAt.current = null;
      if (at && at[0] === e.clientX && at[1] === e.clientY) onDoubleClick();
    },
  };
}
