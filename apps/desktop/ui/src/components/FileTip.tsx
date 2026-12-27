// The ⓘ beside a model file (#1726): the technical details of the file (format, bits per weight, size,
// memory needed, where it runs) for the people who want them, in a tooltip.
//
// Two kinds, for where it sits:
// - "button" (Settings, the download list): a real button in the Tab order. Hover, focus, Enter or Space open the
//   tooltip, a click keeps it open, Esc closes it and leaves focus on the button.
// - "menu" (the model menu): a menu row may not hold a button, so the ⓘ is an image. The tooltip opens over it on
//   hover, and for the row the arrow keys are on after a short pause. Clicking it never picks the row.
// Either way the details are always in the page as text the control (or the row) is described by.

import * as RTooltip from "@radix-ui/react-tooltip";
import { Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { detailsText, type FileDetails } from "../modelFiles";
import { ICON } from "./primitives";

/** How long the keyboard rests on a menu row before its tooltip opens. */
const FOCUS_DELAY_MS = 350;

function Body({ details }: { details: FileDetails }) {
  return (
    <>
      <strong className="mf-tip-title">{details.title}</strong>
      <dl className="mf-tip-lines">
        {details.lines.map(([name, value]) => (
          <div key={name} className="mf-tip-line">
            <dt>{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      {details.compare !== null && <p className="mf-tip-compare">{details.compare}</p>}
    </>
  );
}

export function FileTip({
  id,
  details,
  kind,
  label,
}: {
  /** Names the text the control (or the menu row) is described by; unique on the page. */
  id: string;
  details: FileDetails;
  kind: "button" | "menu";
  /** The control's name when it is a button: "About this file: Qwen3 30B A3B, Best quality". */
  label: string;
}) {
  const [open, setOpen] = useState(false);
  const [rowFocused, setRowFocused] = useState(false);
  const anchor = useRef<HTMLElement | null>(null);

  // In a menu the row is what has focus: its tooltip follows the arrow keys, after a pause.
  useEffect(() => {
    if (kind !== "menu") return;
    const row = anchor.current?.closest<HTMLElement>('[role^="menuitem"]');
    if (row === null || row === undefined) return;
    let timer: number | undefined;
    const on = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => setRowFocused(true), FOCUS_DELAY_MS);
    };
    const off = () => {
      window.clearTimeout(timer);
      setRowFocused(false);
    };
    row.addEventListener("focus", on);
    row.addEventListener("blur", off);
    if (document.activeElement === row) on();
    return () => {
      window.clearTimeout(timer);
      row.removeEventListener("focus", on);
      row.removeEventListener("blur", off);
    };
  }, [kind]);

  const hidden = (
    <span id={id} className="sr-only">
      {detailsText(details)}
    </span>
  );
  const content = (
    <RTooltip.Portal>
      <RTooltip.Content className="mf-tip" side={kind === "menu" ? "right" : "bottom"} align="start" sideOffset={8} collisionPadding={8}>
        <Body details={details} />
      </RTooltip.Content>
    </RTooltip.Portal>
  );

  if (kind === "button") {
    return (
      <RTooltip.Provider delayDuration={300}>
        <RTooltip.Root open={open} onOpenChange={setOpen}>
          {hidden}
          <RTooltip.Trigger asChild>
            <button
              type="button"
              className="mf-info"
              aria-label={label}
              aria-describedby={id}
              // Radix closes on the press; the click then keeps it open.
              onClick={() => setOpen(true)}
              data-testid="file-info"
            >
              <Info {...ICON} aria-hidden="true" />
            </button>
          </RTooltip.Trigger>
          {content}
        </RTooltip.Root>
      </RTooltip.Provider>
    );
  }

  return (
    <RTooltip.Provider delayDuration={300}>
      <RTooltip.Root open={open || rowFocused} onOpenChange={setOpen}>
        {hidden}
        <RTooltip.Trigger asChild>
          <span
            ref={(el) => {
              anchor.current = el;
            }}
            className="mf-info"
            aria-hidden="true"
            data-testid="file-info"
            // The row isn't picked by a press on the ⓘ.
            onPointerDown={(e) => e.stopPropagation()}
            onPointerUp={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setOpen(true);
            }}
          >
            <Info {...ICON} />
          </span>
        </RTooltip.Trigger>
        {content}
      </RTooltip.Root>
    </RTooltip.Provider>
  );
}
