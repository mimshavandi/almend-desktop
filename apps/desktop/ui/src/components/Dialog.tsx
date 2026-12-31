import * as RDialog from "@radix-ui/react-dialog";
import { X } from "lucide-react";
import type { ReactNode, RefObject } from "react";
import { useT } from "../messages/useT";
import { ICON, IconButton } from "./primitives";

/**
 * Design-system dialog (#174) for work done in a layer above the page, such as adding a
 * model. Confirms use ConfirmDialog (alert dialog), never this.
 *
 * - `role="dialog"`, labelled by its title; focus is trapped inside while it is open.
 * - Focus starts on the body's first control (or the dialog itself), never on Close.
 * - Esc and the close button close it; focus returns to `returnFocusTo` (or the trigger).
 * - `size="large"` is wide and tall; on a narrow window every dialog fills the window.
 */
export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  size = "large",
  returnFocusTo,
  leaveFocus,
  focusFirst,
  testId,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  /** One line under the title, read with it. */
  description?: string;
  children: ReactNode;
  size?: "large" | "medium";
  /** Where focus goes on close when it isn't the element that opened it. */
  returnFocusTo?: RefObject<HTMLElement | null>;
  /** While `true` at close, focus is not given back to anything: the caller moves it itself. */
  leaveFocus?: RefObject<boolean>;
  /** The field to focus when it opens, instead of the first control (the close button). */
  focusFirst?: RefObject<HTMLElement | null>;
  testId?: string;
}) {
  const t = useT("common");
  return (
    <RDialog.Root open={open} onOpenChange={onOpenChange}>
      <RDialog.Portal>
        <RDialog.Overlay className="dn-dialog-overlay" />
        <RDialog.Content
          className={`dn-dialog dn-dialog-${size}`}
          data-testid={testId}
          {...(description === undefined ? { "aria-describedby": undefined } : {})}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            const wanted = focusFirst?.current;
            if (wanted) {
              wanted.focus();
              return;
            }
            // Start in the body, not on Close: focus opens Close's tooltip, and the first Esc
            // would then only close the tooltip, not the dialog.
            const content = e.currentTarget as HTMLElement;
            const first = content.querySelector<HTMLElement>(
              '.dn-dialog-body :is(input, select, textarea, button, a[href], [tabindex]):not([disabled]):not([tabindex="-1"])',
            );
            (first ?? content).focus();
          }}
          onCloseAutoFocus={(e) => {
            // Closed by choosing something that moves focus elsewhere: nothing is given back.
            if (leaveFocus?.current === true) {
              e.preventDefault();
              return;
            }
            // An element that left the page (a collapsed sidebar's row) can't take focus back.
            const el = returnFocusTo?.current;
            if (el?.isConnected) {
              e.preventDefault();
              el.focus();
            }
          }}
        >
          <div className="dn-dialog-head">
            <RDialog.Title className="dn-dialog-title">{title}</RDialog.Title>
            <RDialog.Close asChild>
              <IconButton label={t("dialog-close")}>
                <X {...ICON} aria-hidden="true" />
              </IconButton>
            </RDialog.Close>
          </div>
          {description !== undefined && (
            <RDialog.Description className="dn-help">{description}</RDialog.Description>
          )}
          <div className="dn-dialog-body">{children}</div>
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}
