// The chat's actions (design: ChatMenu): one list of entries, opened from
// the sidebar row's "…" and from the chat title in the top bar, so both always offer the same.

import { FileDown, FolderInput, FolderPlus, Pencil, Pin, PinOff, Trash2 } from "lucide-react";
import type { Id, ProjectSummary } from "../ipc/types";
import type { MenuEntry } from "./DropdownMenu";
import { ICON } from "./primitives";

/** The longest chat name the store keeps. */
export const TITLE_MAX = 200;

/** Why an incognito chat has no Pin: it is gone when it closes. */
export const INCOGNITO_NO_PIN = "Incognito chats can't be pinned";

/** Why a name can't be saved, or `null` when it can. */
export function titleError(title: string): string | null {
  return title === "" || title.length > TITLE_MAX ? `A chat name is 1–${TITLE_MAX} characters.` : null;
}

/** Said to screen readers in the Move to project submenu (it was the composer picker's description). */
export function moveDescription(projects: ProjectSummary[], projectId: Id | null): string {
  const chosen = projects.find((x) => x.id === projectId);
  return chosen === undefined
    ? "This chat isn't in a project. Choose one to give it that project's instructions."
    : `In ${chosen.name}. Its instructions apply from the next message.`;
}

export interface ChatMenuOptions {
  projects: ProjectSummary[];
  /** The chat's project (for a new chat, the one it will start in). */
  projectId: Id | null;
  onRename: () => void;
  /** Where focus goes after Rename: the name field. */
  renameField: () => HTMLElement | null;
  onMove: (projectId: Id | null) => void | Promise<void>;
  /** Opens a new project; the chat moves into it once it is created. Absent: no entry. */
  onNewProject?: (() => void) | undefined;
  /** Saves the chat as a folder (Markdown and its artifacts). */
  onExport: () => void | Promise<void>;
  onDelete: () => void;
  /** Pin or unpin the chat; absent: no entry. */
  pin?: { pinned: boolean; onToggle: () => void | Promise<void>; unavailable?: string | undefined } | undefined;
  /** Where focus goes after Delete (the trigger may be gone). */
  afterDelete?: (() => HTMLElement | null) | undefined;
  /** Rename and Delete need a saved chat: the reason they are off for a new one. */
  unsaved?: string | undefined;
  /** An incognito chat has no Move entry (it can't be moved into a project) and no Export entry (a copy on disk would outlast it). */
  incognito?: boolean | undefined;
}

/** Pin or Unpin, Rename, Move to project ▸ (No project, the projects, New project…), Export chat…, Delete. */
export function chatMenuEntries(o: ChatMenuOptions): MenuEntry[] {
  const exportEntry: MenuEntry = {
    kind: "item",
    label: "Export chat…",
    icon: <FileDown {...ICON} aria-hidden="true" />,
    disabled: o.unsaved,
    failure: "Couldn't export the chat",
    run: o.onExport,
  };
  const pin: MenuEntry[] =
    o.pin === undefined
      ? []
      : [
          {
            kind: "item",
            label: o.pin.pinned ? "Unpin" : "Pin",
            icon: o.pin.pinned ? <PinOff {...ICON} aria-hidden="true" /> : <Pin {...ICON} aria-hidden="true" />,
            disabled: o.unsaved ?? o.pin.unavailable,
            failure: o.pin.pinned ? "Couldn't unpin the chat" : "Couldn't pin the chat",
            run: o.pin.onToggle,
          },
        ];
  const move: MenuEntry = {
      kind: "choice",
      label: "Move to project",
      icon: <FolderInput {...ICON} aria-hidden="true" />,
      groupLabel: "Project",
      value: o.projectId ?? "",
      options: [{ value: "", label: "No project" }, ...o.projects.map((x) => ({ value: x.id, label: x.name }))],
      showValue: true,
      hideValue: "",
      description: moveDescription(o.projects, o.projectId),
      failure: "Couldn't move the chat",
      onChoose: (v: string) => o.onMove(v === "" ? null : v),
      extra:
        o.onNewProject === undefined
          ? undefined
          : {
              label: "New project…",
              icon: <FolderPlus {...ICON} aria-hidden="true" />,
              failure: "Couldn't open a new project",
              run: o.onNewProject,
            },
  };
  return [
    ...pin,
    {
      kind: "item",
      label: "Rename",
      icon: <Pencil {...ICON} aria-hidden="true" />,
      disabled: o.unsaved,
      failure: "Couldn't rename the chat",
      run: o.onRename,
      focusAfter: o.renameField,
    },
    ...(o.incognito === true ? [] : [move, exportEntry]),
    { kind: "separator" },
    {
      kind: "item",
      label: "Delete",
      icon: <Trash2 {...ICON} aria-hidden="true" />,
      danger: true,
      disabled: o.unsaved,
      failure: "Couldn't delete the chat",
      run: o.onDelete,
      focusAfter: o.afterDelete,
    },
  ];
}
