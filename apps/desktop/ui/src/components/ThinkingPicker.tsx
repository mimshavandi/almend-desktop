// How much the model thinks before it answers, next to the chat's model picker (#1548, Design
// System "ThinkingPicker"). One menu of Auto and the levels this model has; a model without any
// has no button. The choice is the chat's own and applies from the next answer.

import * as RMenu from "@radix-ui/react-dropdown-menu";
import { Brain, Check, ChevronDown } from "lucide-react";
import type { ThinkingLevel } from "../ipc/types";
import { AUTO_HELP, levelHelp, wordFor } from "../thinking";
import { ICON } from "./primitives";

const AUTO = "auto";

export function ThinkingPicker({
  levels,
  value,
  streaming,
  alwaysOn,
  onPick,
}: {
  /** The levels the chat's model has, in order. Empty: nothing is drawn. */
  levels: ThinkingLevel[];
  /** The level in use; `null` is Auto. */
  value: ThinkingLevel | null;
  /** A reply is streaming: the choice applies to the next one, so it can still be made. */
  streaming: boolean;
  /** The model's name when it always thinks (no Off): the menu says so in one line. */
  alwaysOn: string | null;
  onPick: (level: ThinkingLevel | null) => void;
}) {
  if (levels.length === 0) return null;
  const word = value === null ? "Auto" : wordFor(value, levels);
  return (
    <RMenu.Root>
      <RMenu.Trigger asChild>
        <button
          type="button"
          className="model-picker thinking-picker"
          aria-label={`Thinking level, ${word}`}
          title={streaming ? "Applies from the next answer" : undefined}
        >
          <Brain {...ICON} aria-hidden="true" />
          <span className="thinking-picker-word">{word}</span>
          <ChevronDown {...ICON} aria-hidden="true" />
        </button>
      </RMenu.Trigger>
      <RMenu.Portal>
        <RMenu.Content className="dn-menu thinking-menu" align="end" sideOffset={4}>
          {streaming && <RMenu.Label className="dn-help thinking-note">Applies from the next answer</RMenu.Label>}
          <RMenu.RadioGroup
            value={value ?? AUTO}
            onValueChange={(v) => onPick(v === AUTO ? null : (v as ThinkingLevel))}
          >
            <RMenu.RadioItem value={AUTO} className="dn-menu-item model-picker-item">
              <span className="dn-menu-check-slot">
                <RMenu.ItemIndicator className="dn-menu-check">
                <Check {...ICON} aria-hidden="true" />
                </RMenu.ItemIndicator>
              </span>
              <span className="model-picker-label">
                Auto
                <span className="dn-help model-picker-source">{AUTO_HELP}</span>
              </span>
            </RMenu.RadioItem>
            {levels.map((l) => (
              <RMenu.RadioItem key={l} value={l} className="dn-menu-item model-picker-item">
                <span className="dn-menu-check-slot">
                  <RMenu.ItemIndicator className="dn-menu-check">
                  <Check {...ICON} aria-hidden="true" />
                  </RMenu.ItemIndicator>
                </span>
                <span className="model-picker-label">
                  {wordFor(l, levels)}
                  <span className="dn-help model-picker-source">{levelHelp(l, levels)}</span>
                </span>
              </RMenu.RadioItem>
            ))}
          </RMenu.RadioGroup>
          {alwaysOn !== null && (
            <>
              <RMenu.Separator className="dn-menu-sep" />
              <RMenu.Label className="dn-help thinking-note">{alwaysOn} always thinks, so there is no Off.</RMenu.Label>
            </>
          )}
        </RMenu.Content>
      </RMenu.Portal>
    </RMenu.Root>
  );
}
