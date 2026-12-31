// The chat's actions (design: ChatMenu): one list of entries, opened from
// the sidebar row's "…" and from the chat title in the top bar, so both always offer the same.

import { FileDown, FolderInput, FolderPlus, Pencil, Pin, PinOff, Trash2 } from "lucide-react";
import type { Id, ProjectSummary } from "../ipc/types";
import type { T } from "../messages/useT";
import type { MenuEntry } from "./DropdownMenu";
import { ICON } from "./primitives";

/** The longest chat name the store keeps. */
export const TITLE_MAX = 200;

/** Why a name can't be saved, or `null` when it can. */
export function titleError(title: string, t: T): string | null {
  return title === "" || title.length > TITLE_MAX ? t("title-invalid", { max: t.num(TITLE_MAX) }) : null;
}

/** Said to screen readers in the Move to project submenu (it was the composer picker's description). */
export function moveDescription(projects: ProjectSummary[], projectId: Id | null, t: T): string {
  const chosen = projects.find((x) => x.id === projectId);
  return chosen === undefined ? t("move-description-none") : t("move-description-in", { project: chosen.name });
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
  pin?: { pinned: boolean; onToggle: () => void | Promise<void> } | undefined;
  /** Where focus goes after Delete (the trigger may be gone). */
  afterDelete?: (() => HTMLElement | null) | undefined;
  /** Rename and Delete need a saved chat: the reason they are off for a new one. */
  unsaved?: string | undefined;
  /** An incognito chat has no Move entry (it can't be moved into a project) and no Export entry (a copy on disk would outlast it). */
  incognito?: boolean | undefined;
}

/** Pin or Unpin, Rename, Move to project ▸ (No project, the projects, New project…), Export chat…, Delete. */
export function chatMenuEntries(t: T, o: ChatMenuOptions): MenuEntry[] {
  const exportEntry: MenuEntry = {
    kind: "item",
    label: t("menu-export"),
    icon: <FileDown {...ICON} aria-hidden="true" />,
    disabled: o.unsaved,
    failure: t("export-failed"),
    run: o.onExport,
  };
  const pin: MenuEntry[] =
    o.pin === undefined
      ? []
      : [
          {
            kind: "item",
            label: t(o.pin.pinned ? "menu-unpin" : "menu-pin"),
            icon: o.pin.pinned ? <PinOff {...ICON} aria-hidden="true" /> : <Pin {...ICON} aria-hidden="true" />,
            // An incognito chat can't be pinned: it is gone when it closes.
            disabled: o.unsaved ?? (o.incognito === true ? t("pin-incognito") : undefined),
            failure: t(o.pin.pinned ? "unpin-failed" : "pin-failed"),
            run: o.pin.onToggle,
          },
        ];
  const move: MenuEntry = {
      kind: "choice",
      label: t("menu-move"),
      icon: <FolderInput {...ICON} aria-hidden="true" />,
      groupLabel: t("menu-project-group"),
      value: o.projectId ?? "",
      options: [{ value: "", label: t("menu-no-project") }, ...o.projects.map((x) => ({ value: x.id, label: x.name }))],
      showValue: true,
      hideValue: "",
      description: moveDescription(o.projects, o.projectId, t),
      failure: t("move-failed"),
      onChoose: (v: string) => o.onMove(v === "" ? null : v),
      extra:
        o.onNewProject === undefined
          ? undefined
          : {
              label: t("menu-new-project"),
              icon: <FolderPlus {...ICON} aria-hidden="true" />,
              failure: t("new-project-failed"),
              run: o.onNewProject,
            },
  };
  return [
    ...pin,
    {
      kind: "item",
      label: t("menu-rename"),
      icon: <Pencil {...ICON} aria-hidden="true" />,
      disabled: o.unsaved,
      failure: t("rename-failed"),
      run: o.onRename,
      focusAfter: o.renameField,
    },
    ...(o.incognito === true ? [] : [move, exportEntry]),
    { kind: "separator" },
    {
      kind: "item",
      label: t("menu-delete"),
      icon: <Trash2 {...ICON} aria-hidden="true" />,
      danger: true,
      disabled: o.unsaved,
      failure: t("delete-failed"),
      run: o.onDelete,
      focusAfter: o.afterDelete,
    },
  ];
}
