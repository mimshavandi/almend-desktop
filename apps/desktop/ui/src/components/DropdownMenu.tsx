import * as RMenu from "@radix-ui/react-dropdown-menu";
import { Check, ChevronRight } from "lucide-react";
import { useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { errorMessage } from "../ipc/types";
import { Button, ICON, IconButton } from "./primitives";
import { useToast } from "./toast";

/** One option of a choice; `hint` is a line under its label, e.g. what a skill does. */
export type MenuOption = { value: string; label: string; hint?: string | undefined };

/**
 * One entry of a {@link DropdownMenu}.
 * - `item`: an action. `run` may be async; if it fails, the menu shows `failure` with the
 *   error as a toast. Nothing is retried or swallowed.
 * - `choice`: a submenu where exactly one value is chosen (the current one is marked).
 * - `info`: a labelled group of plain lines at the top (not focusable; arrow keys skip it).
 * - `radio`: the same choice, in the menu itself rather than a submenu.
 * - `separator`.
 */
export type MenuEntry =
  | {
      kind: "item";
      label: string;
      icon?: ReactNode;
      danger?: boolean;
      /** Why it can't be used right now; the item shows disabled with this as its hint. */
      disabled?: string | undefined;
      /** Shown on the right of an enabled item, e.g. a status or a count. */
      end?: ReactNode;
      /** Toast title when `run` fails, e.g. "Couldn't delete the chat". */
      failure: string;
      run: () => void | Promise<void>;
      /**
       * Where focus goes once the menu has closed, when not back to the trigger (it may be
       * gone, or the action opened a field). Called after `run` starts.
       */
      focusAfter?: (() => HTMLElement | null) | undefined;
    }
  | {
      kind: "choice";
      label: string;
      icon?: ReactNode;
      /** Accessible name of the choice group inside the submenu. */
      groupLabel: string;
      value: string;
      options: MenuOption[];
      failure: string;
      onChoose: (value: string) => void | Promise<void>;
      /** Shows the chosen option's label on the right of the entry (not for `hideValue`). */
      showValue?: boolean;
      /** A value whose label isn't shown on the entry, e.g. "No project". */
      hideValue?: string;
      /** The group's accessible description, e.g. what choosing does. */
      description?: string;
      /** An action after the choices and a separator, e.g. "New project…". */
      extra?: { label: string; icon?: ReactNode; failure: string; run: () => void | Promise<void> } | undefined;
    }
  | {
      kind: "radio";
      /** Accessible name of the choice group. */
      groupLabel: string;
      value: string;
      options: MenuOption[];
      failure: string;
      onChoose: (value: string) => void | Promise<void>;
      /** Shows the chosen option's label on the right of the entry (not for `hideValue`). */
      showValue?: boolean;
      /** A value whose label isn't shown on the entry, e.g. "No project". */
      hideValue?: string;
      /** The group's accessible description, e.g. what choosing does. */
      description?: string;
      /** An action after the choices and a separator, e.g. "New project…". */
      extra?: { label: string; icon?: ReactNode; failure: string; run: () => void | Promise<void> } | undefined;
    }
  | { kind: "info"; label: string; lines: string[] }
  | { kind: "separator" };

/**
 * Design-system menu (ADR-0010 §4) on Radix DropdownMenu: an icon trigger with a name;
 * arrow keys, Home/End, typeahead and Esc; submenus; focus back to the trigger on close
 * (or to `focusAfter`). Failures of an action show as a toast (#166, no silent fallbacks).
 */
export function DropdownMenu({
  label,
  trigger,
  entries,
  triggerClassName,
  testId,
  textTrigger = false,
  text,
  align = "end",
  triggerRef,
  onTriggerKeyDown,
  side = "bottom",
  triggerSize = "sm",
  disabled = false,
  triggerNote,
  triggerDescribedBy,
}: {
  /** The trigger's accessible name, e.g. "More actions for “Report”". */
  label: string;
  trigger: ReactNode;
  entries: MenuEntry[];
  triggerClassName?: string;
  testId?: string;
  /** A plain button showing `trigger` (text and a chevron) instead of an icon button. */
  textTrigger?: boolean;
  /** A trigger with a visible name (`trigger` is its icon) instead of an icon button. */
  text?: string;
  align?: "start" | "end";
  /** The trigger, for returning focus to it from a dialog the menu opened. */
  triggerRef?: React.RefObject<HTMLElement | null>;
  onTriggerKeyDown?: (e: KeyboardEvent<HTMLButtonElement>) => void;
  /** Where the menu opens; "top" for a trigger at the bottom of the window (the composer). */
  side?: "top" | "bottom";
  triggerSize?: "sm" | "md";
  disabled?: boolean;
  /** A second line in the icon trigger's tooltip, also its accessible description. */
  triggerNote?: string | undefined;
  /** The id of an element that describes the trigger. */
  triggerDescribedBy?: string | undefined;
}) {
  const toast = useToast();
  const focusNext = useRef<(() => HTMLElement | null) | null>(null);
  const menuId = useId();

  const attempt = (failure: string, f: () => void | Promise<void>) => {
    try {
      const r = f();
      if (r instanceof Promise) {
        r.catch((e: unknown) => toast({ tone: "error", title: `${failure}. ${errorMessage(e)}` }));
      }
    } catch (e) {
      toast({ tone: "error", title: `${failure}. ${errorMessage(e)}` });
    }
  };

  return (
    <RMenu.Root modal={false}>
      <RMenu.Trigger asChild>
        {textTrigger ? (
          <button
            ref={triggerRef as React.Ref<HTMLButtonElement>}
            type="button"
            aria-label={label}
            className={triggerClassName}
            data-testid={testId}
            disabled={disabled}
            aria-describedby={triggerDescribedBy}
            onKeyDown={onTriggerKeyDown}
          >
            {trigger}
          </button>
        ) : text !== undefined ? (
          <Button ref={triggerRef as React.Ref<HTMLButtonElement>} variant="secondary" icon={trigger} aria-label={label} className={triggerClassName} data-testid={testId}>
            {text}
          </Button>
        ) : (
          <IconButton
            ref={triggerRef as React.Ref<HTMLButtonElement>}
            size={triggerSize}
            label={label}
            note={triggerNote}
            className={triggerClassName}
            data-testid={testId}
            disabled={disabled}
            aria-describedby={triggerDescribedBy}
          >
            {trigger}
          </IconButton>
        )}
      </RMenu.Trigger>
      <RMenu.Portal>
        <RMenu.Content
          className="dn-menu"
          align={align}
          side={side}
          sideOffset={4}
          onCloseAutoFocus={(e) => {
            const next = focusNext.current;
            focusNext.current = null;
            if (next === null) return; // Radix puts focus back on the trigger.
            e.preventDefault();
            // After React has rendered what the action changed (a field, a removed row).
            requestAnimationFrame(() => next()?.focus());
          }}
        >
          {entries.map((entry, i) => {
            if (entry.kind === "separator") return <RMenu.Separator key={`sep-${i}`} className="dn-menu-sep" />;
            if (entry.kind === "info") {
              return (
                <RMenu.Group key={`info-${i}`} aria-label={entry.label} className="dn-menu-info">
                  {entry.lines.map((line, j) => (
                    <RMenu.Label key={j} className="dn-menu-info-line">
                      {line}
                    </RMenu.Label>
                  ))}
                </RMenu.Group>
              );
            }
            if (entry.kind === "radio") {
              return (
                <RMenu.RadioGroup
                  key={`radio-${entry.groupLabel}`}
                  aria-label={entry.groupLabel}
                  value={entry.value}
                  onValueChange={(v) => {
                    if (v !== entry.value) attempt(entry.failure, () => entry.onChoose(v));
                  }}
                >
                  <RadioOptions options={entry.options} />
                </RMenu.RadioGroup>
              );
            }
            if (entry.kind === "item") {
              return (
                <RMenu.Item
                  key={`item-${i}-${entry.label}`}
                  className={`dn-menu-item${entry.danger === true ? " is-danger" : ""}`}
                  disabled={entry.disabled !== undefined}
                  onSelect={() => {
                    focusNext.current = entry.focusAfter ?? null;
                    attempt(entry.failure, entry.run);
                  }}
                >
                  {entry.icon}
                  <span className="dn-menu-label">{entry.label}</span>
                  {entry.disabled !== undefined ? (
                    <span className="dn-menu-hint">{entry.disabled}</span>
                  ) : (
                    entry.end !== undefined && <span className="dn-menu-end">{entry.end}</span>
                  )}
                </RMenu.Item>
              );
            }
            const shown =
              entry.showValue === true && entry.value !== entry.hideValue
                ? entry.options.find((o) => o.value === entry.value)?.label
                : undefined;
            const extra = entry.extra;
            const descId = entry.description !== undefined ? `${menuId}-d${i}` : undefined;
            return (
              <RMenu.Sub key={entry.label}>
                <RMenu.SubTrigger className="dn-menu-item">
                  {entry.icon}
                  <span>{entry.label}</span>
                  {shown !== undefined && <span className="dn-menu-value">{shown}</span>}
                  <ChevronRight {...ICON} className="dn-menu-chevron" aria-hidden="true" />
                </RMenu.SubTrigger>
                <RMenu.Portal>
                  <RMenu.SubContent className="dn-menu" sideOffset={4} alignOffset={-4}>
                    {descId !== undefined && (
                      <span id={descId} className="dn-visually-hidden">
                        {entry.description}
                      </span>
                    )}
                    <RMenu.RadioGroup
                      aria-label={entry.groupLabel}
                      aria-describedby={descId}
                      value={entry.value}
                      onValueChange={(v) => {
                        if (v !== entry.value) attempt(entry.failure, () => entry.onChoose(v));
                      }}
                    >
                      <RadioOptions options={entry.options} />
                    </RMenu.RadioGroup>
                    {extra !== undefined && (
                      <>
                        <RMenu.Separator className="dn-menu-sep" />
                        <RMenu.Item className="dn-menu-item" onSelect={() => attempt(extra.failure, extra.run)}>
                          {extra.icon}
                          <span>{extra.label}</span>
                        </RMenu.Item>
                      </>
                    )}
                  </RMenu.SubContent>
                </RMenu.Portal>
              </RMenu.Sub>
            );
          })}
        </RMenu.Content>
      </RMenu.Portal>
    </RMenu.Root>
  );
}

function RadioOptions({ options }: { options: MenuOption[] }) {
  return (
    <>
      {options.map((o) => (
        <RMenu.RadioItem
          key={o.value}
          value={o.value}
          className={`dn-menu-item${o.hint !== undefined ? " dn-menu-item-hinted" : ""}`}
        >
          {o.hint !== undefined ? (
            <span className="dn-menu-text">
              <span>{o.label}</span>
              <span className="dn-menu-sub">{o.hint}</span>
            </span>
          ) : (
            <span>{o.label}</span>
          )}
          <RMenu.ItemIndicator className="dn-menu-check">
            <Check {...ICON} aria-hidden="true" />
          </RMenu.ItemIndicator>
        </RMenu.RadioItem>
      ))}
    </>
  );
}
