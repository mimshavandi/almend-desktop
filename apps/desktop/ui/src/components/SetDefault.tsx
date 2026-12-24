// "Set as default" on a model row (#219): sets the task's slot to this model. A model shows it
// for each task it suits (Chat for chat models; Project search for embedding models on this
// device, the only ones search can use). Once set, the row says "Default for <task>" instead ("Default for new chats" for Chat, #1049).
// One task left to set: a button that names it ("Use for Chat"). Several: a single
// "Set as default" menu that lists them, so the row keeps one text button on one line.

import * as RMenu from "@radix-ui/react-dropdown-menu";
import { ChevronDown } from "lucide-react";
import { createContext, useContext } from "react";
import type { ModelCatalog, SlotInfo } from "../ipc/types";
import { Badge, Button, ICON } from "./primitives";

export interface Defaults {
  catalog: ModelCatalog;
  /** Saves `modelRef` as `slot`'s model and confirms it ("Now used for Chat"). */
  setDefault: (slot: SlotInfo, modelRef: string, name: string) => void;
}

export const DefaultsContext = createContext<Defaults | null>(null);

/** The tasks a listed, usable model suits. */
export function tasksFor(catalog: ModelCatalog, modelRef: string): SlotInfo[] {
  const model = catalog.models.find((m) => m.model_ref === modelRef);
  if (model === undefined || !model.available) return [];
  return catalog.slots.filter(
    (s) => model.capabilities.includes(s.capability) && (s.slot_id !== "embed" || model.source === "local"),
  );
}

export function SetDefault({
  modelRef,
  name,
  menuLabel = "Set as default",
}: {
  modelRef: string;
  name: string;
  /** The text of the menu button; the provider rows say "Default for…" (#1138). */
  menuLabel?: string;
}) {
  const d = useContext(DefaultsContext);
  if (d === null) return null;
  const tasks = tasksFor(d.catalog, modelRef);
  const isDefault = (slot: SlotInfo) => d.catalog.settings.slots[slot.slot_id] === modelRef;
  const open = tasks.filter((slot) => !isDefault(slot));
  // The first-run tour points at the control that sets the Chat task, whichever form it has, and
  // says which form that is so its text can name the control (tour/steps.ts `coachText`).
  const forChat = open.some((slot) => slot.slot_id === "chat");
  const tourMark = (form: "button" | "menu") => (forChat ? { "data-tour": "choose-model", "data-tour-control": form } : {});
  return (
    <>
      {tasks.filter(isDefault).map((slot) => (
        <Badge key={slot.slot_id} tone="accent">
          Default for {useFor(slot)}
        </Badge>
      ))}
      {open.length === 1 && (
        <Button
          size="sm"
          aria-label={`Use for ${useFor(open[0]!)} (${name})`}
          onClick={() => d.setDefault(open[0]!, modelRef, name)}
          {...tourMark("button")}
        >
          Use for {useFor(open[0]!)}
        </Button>
      )}
      {open.length > 1 && (
        <RMenu.Root modal={false}>
          <RMenu.Trigger asChild>
            <Button size="sm" aria-label={`${menuLabel} (${name})`} {...tourMark("menu")}>
              {menuLabel}
              <ChevronDown {...ICON} aria-hidden="true" />
            </Button>
          </RMenu.Trigger>
          <RMenu.Portal>
            <RMenu.Content className="dn-menu" align="end" sideOffset={4} aria-label={`Set ${name} as default for`}>
              {open.map((slot) => (
                <RMenu.Item key={slot.slot_id} className="dn-menu-item" onSelect={() => d.setDefault(slot, modelRef, name)}>
                  <span>{slot.label}</span>
                </RMenu.Item>
              ))}
            </RMenu.Content>
          </RMenu.Portal>
        </RMenu.Root>
      )}
    </>
  );
}

// The slot as it reads after "Use for" / "Default for": the New chats slot in lower case.
const useFor = (slot: SlotInfo) => (slot.slot_id === "chat" ? "new chats" : slot.label);
