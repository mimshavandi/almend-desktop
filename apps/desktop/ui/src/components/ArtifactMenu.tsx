// The artifact header's "…" menu (Design System ArtifactHeader, approved 2026-12-19): About (type,
// who made it, the version line), Versions, Next and Previous, Restore, and Permissions… with
// what is allowed or how many answers are waiting. The pane draws it in the view's bar slot.

import { MoreHorizontal, ShieldCheck } from "lucide-react";
import type { RefObject } from "react";
import type { ArtifactDetail, ArtifactVersionView } from "../ipc/types";
import { typeLabel } from "./ArtifactPane";
import { DropdownMenu, type MenuEntry } from "./DropdownMenu";
import { Badge, ICON } from "./primitives";

/** What the Permissions… entry says: answers waiting, or what is allowed. */
export interface PermissionSummary {
  /** Questions the person hasn't answered: new asks, and a changed version's paused grants. */
  waiting: number;
  /** Short names of what is allowed now, e.g. ["Storage"]. */
  allowed: string[];
}

/** "1 waiting", "Storage allowed", "2 allowed", or "Nothing allowed". */
export function permissionStatus(s: PermissionSummary): string {
  if (s.waiting > 0) return `${s.waiting} waiting`;
  if (s.allowed.length === 1) return `${s.allowed[0]} allowed`;
  if (s.allowed.length > 1) return `${s.allowed.length} allowed`;
  return "Nothing allowed";
}

/** The trigger's name: the title, and a waiting permission (the trigger shows a dot for it). */
export function artifactMenuLabel(title: string, waiting: boolean): string {
  return `Artifact options for “${title}”${waiting ? ", a permission is waiting" : ""}`;
}

export interface ArtifactMenuProps {
  detail: ArtifactDetail;
  /** The version on screen. */
  shown: number;
  /** The sandbox's `versionLabel`: "v3 — restored from v1 · you · 11:42". */
  versionLabel: (v: ArtifactVersionView) => string;
  /** "Made by <model>" for a model's version; `null` for the person's own (a restore). */
  madeBy: (v: ArtifactVersionView) => string | null;
  onShow: (n: number) => void;
  /** Absent when restoring isn't offered. */
  onRestore?: ((n: number) => void) | undefined;
  /** `null` when the version on screen asks for nothing (no Permissions… entry). */
  permissions: PermissionSummary | null;
  onOpenPermissions: () => void;
  triggerRef: RefObject<HTMLButtonElement | null>;
}

export function artifactMenuEntries(p: Omit<ArtifactMenuProps, "triggerRef">): MenuEntry[] {
  const versions = p.detail.versions;
  const at = versions.findIndex((v) => v.n === p.shown);
  const v = versions[at];
  const newest = versions.at(-1);
  if (v === undefined || newest === undefined) return [];
  const prev = versions[at - 1];
  const next = versions[at + 1];
  const by = p.madeBy(v);
  const entries: MenuEntry[] = [
    {
      kind: "info",
      label: "About this artifact",
      lines: [
        `${typeLabel(p.detail.artifact_type)} · v${v.n} of ${newest.n}`,
        ...(by === null ? [] : [`AI-generated · Made by ${by}`]),
        p.versionLabel(v),
      ],
    },
    { kind: "separator" },
    {
      kind: "choice",
      label: "Versions",
      groupLabel: "Versions",
      value: String(v.n),
      options: [...versions].reverse().map((x) => ({ value: String(x.n), label: p.versionLabel(x) })),
      failure: "Couldn't show that version",
      onChoose: (n) => p.onShow(Number(n)),
    },
    {
      kind: "item",
      label: "Next version",
      disabled: next === undefined ? "This is the latest" : undefined,
      failure: "Couldn't show the next version",
      run: () => {
        if (next !== undefined) p.onShow(next.n);
      },
    },
    {
      kind: "item",
      label: "Previous version",
      disabled: prev === undefined ? "This is the first" : undefined,
      failure: "Couldn't show the previous version",
      run: () => {
        if (prev !== undefined) p.onShow(prev.n);
      },
    },
  ];
  const restore = p.onRestore;
  if (restore !== undefined && v.n !== newest.n) {
    entries.push({ kind: "item", label: `Restore v${v.n}`, failure: `Couldn't restore v${v.n}`, run: () => restore(v.n) });
  }
  if (p.permissions !== null) {
    const s = p.permissions;
    entries.push(
      { kind: "separator" },
      {
        kind: "item",
        label: "Permissions…",
        icon: <ShieldCheck {...ICON} aria-hidden="true" />,
        end: s.waiting > 0 ? <Badge tone="accent">{permissionStatus(s)}</Badge> : permissionStatus(s),
        failure: "Couldn't open the permissions",
        run: p.onOpenPermissions,
      },
    );
  }
  return entries;
}

export function ArtifactMenu(p: ArtifactMenuProps) {
  const waiting = (p.permissions?.waiting ?? 0) > 0;
  return (
    <DropdownMenu
      label={artifactMenuLabel(p.detail.title, waiting)}
      trigger={
        <>
          <MoreHorizontal {...ICON} aria-hidden="true" />
          {waiting && <span className="artifact-menu-dot" aria-hidden="true" />}
        </>
      }
      triggerClassName="artifact-menu-trigger"
      triggerRef={p.triggerRef}
      testId="artifact-menu"
      entries={artifactMenuEntries(p)}
    />
  );
}
