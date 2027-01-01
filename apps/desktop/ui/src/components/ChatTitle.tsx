// The chat's place in the top bar (design: ChatTopBar): the project, a
// "/", and the chat title, which opens the chat menu (ChatMenu). On the left of the chat column;
// the model chip sits apart on the right.

import { ChevronDown, Folder } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { errorMessage, type Id, type ProjectSummary } from "../ipc/types";
import { useT } from "../messages/useT";
import { chatMenuEntries, TITLE_MAX, titleError } from "./chatMenu";
import { DropdownMenu } from "./DropdownMenu";
import { ICON } from "./primitives";

export interface ChatTitleProps {
  title: string;
  /** The chat's project (for a new chat, the one it will start in), if any. */
  project: ProjectSummary | undefined;
  projects: ProjectSummary[];
  /** `false` for a chat with nothing sent yet: it can be moved, not renamed or deleted. */
  saved: boolean;
  /** An incognito chat has no Move entry (it can't be moved into a project) and no Export entry (a copy on disk would outlast it). */
  incognito?: boolean | undefined;
  onOpenProject: (id: Id) => void;
  /** Rejects with the reason when the name couldn't be saved. */
  onRename: (title: string) => Promise<void>;
  onMove: (projectId: Id | null) => void | Promise<void>;
  onNewProject: () => void;
  onExport: () => void | Promise<void>;
  onDelete: () => void;
  /** Whether the chat is pinned, and how to pin or unpin it. */
  pinned: boolean;
  onTogglePin: () => void | Promise<void>;
}

export function ChatTitle(p: ChatTitleProps) {
  const t = useT("chat");
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState(p.title);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const titleRef = useRef<HTMLButtonElement>(null);
  // Focus goes back to the title once it is rendered again: the field replaces it while renaming.
  const [backToTitle, setBackToTitle] = useState(false);

  useEffect(() => {
    if (!renaming) return;
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [renaming]);

  useEffect(() => {
    if (renaming || !backToTitle) return;
    titleRef.current?.focus();
    setBackToTitle(false);
  }, [renaming, backToTitle]);

  const start = () => {
    if (!p.saved) return;
    setDraft(p.title);
    setError(null);
    setRenaming(true);
  };

  const stop = () => {
    setRenaming(false);
    setError(null);
    setBackToTitle(true);
  };

  const save = async () => {
    const name = draft.trim();
    if (name === p.title) return stop();
    const invalid = titleError(name, t);
    if (invalid !== null) {
      setError(invalid);
      return;
    }
    setSaving(true);
    try {
      await p.onRename(name);
      stop();
    } catch (e) {
      // The text stays, so nothing typed is lost.
      setError(t("rename-failed-reason", { reason: errorMessage(e) }));
    } finally {
      setSaving(false);
    }
  };

  return (
    // The empty space of the path stays a drag region (the buttons in it are not).
    <nav className="chat-path" aria-label={t("chat-path-label")} data-tauri-drag-region>
      {p.project !== undefined && (
        <>
          <button
            type="button"
            className="chat-path-project"
            title={p.project.name}
            aria-label={t("open-project-label", { name: p.project.name })}
            onClick={() => p.onOpenProject(p.project!.id)}
            data-testid="titlebar-project"
          >
            <Folder {...ICON} aria-hidden="true" />
            <span className="chat-path-text">{p.project.name}</span>
          </button>
          <span className="chat-path-sep" aria-hidden="true">
            /
          </span>
        </>
      )}
      {renaming ? (
        <form
          className="chat-path-rename"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <input
            ref={inputRef}
            aria-label={t("chat-name-label")}
            value={draft}
            maxLength={TITLE_MAX + 1}
            disabled={saving}
            aria-invalid={error !== null || undefined}
            aria-describedby={error !== null ? "titlebar-rename-error" : undefined}
            onChange={(e) => {
              setDraft(e.target.value);
              setError(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                setDraft(p.title);
                stop();
              }
            }}
            onBlur={() => {
              if (!saving && error === null) void save();
            }}
          />
          {error !== null && (
            <span id="titlebar-rename-error" className="dn-field-error chat-path-error" role="alert">
              {error}
            </span>
          )}
        </form>
      ) : (
        <DropdownMenu
          textTrigger
          align="start"
          label={t("chat-title-menu-label", { title: p.title })}
          triggerClassName="chat-path-title titlebar-title"
          testId="titlebar-chat-menu"
          triggerRef={titleRef}
          onTriggerKeyDown={(e) => {
            if (e.key === "F2") {
              e.preventDefault();
              start();
            }
          }}
          trigger={
            <>
              <span className="chat-path-text" title={p.title}>
                {p.title}
              </span>
              <ChevronDown {...ICON} className="chat-path-chevron" aria-hidden="true" />
            </>
          }
          entries={chatMenuEntries(t, {
            projects: p.projects,
            projectId: p.project?.id ?? null,
            onRename: start,
            renameField: () => inputRef.current,
            onMove: p.onMove,
            onNewProject: p.onNewProject,
            onExport: p.onExport,
            onDelete: p.onDelete,
            pin: { pinned: p.pinned, onToggle: p.onTogglePin },
            afterDelete: () => document.querySelector<HTMLElement>('[data-testid="new-chat"]'),
            unsaved: p.saved ? undefined : t("menu-unsaved"),
            incognito: p.incognito,
          })}
        />
      )}
    </nav>
  );
}
