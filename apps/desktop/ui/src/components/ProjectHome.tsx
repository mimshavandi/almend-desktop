import { ArrowUp, Folder, FolderInput, MoreHorizontal, Pencil, Pin, PinOff, Settings, Trash2 } from "lucide-react";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type Conversation, type Id, type ProjectFile, type ProjectSummary } from "../ipc/types";
import { useT } from "../messages/useT";
import { DropdownMenu } from "./DropdownMenu";
import { formatBytes } from "./LocalModels";
import { Button, ICON, IconButton } from "./primitives";
import { counted, whenIn } from "./projectText";

/** Chats shown before "Show all". */
const RECENT_SHOWN = 6;
const EXCERPT_MAX = 140;

export type SettingsTarget = "details" | "files" | "definitions";

type Summary =
  | { kind: "loading" }
  | { kind: "ready"; files: ProjectFile[]; terms: number; metrics: number; joins: number; drafts: number }
  | { kind: "error"; message: string };

/**
 * A project's home (#1141): its chats first, with a composer that starts a chat in it. The
 * instructions, files and definitions sit in a summary beside the chats; "Project settings"
 * opens the page that edits them.
 */
export function ProjectHome({
  api,
  project,
  chats,
  pinnedChats,
  projectPinned,
  ready,
  onConnect,
  onStart,
  onOpenChat,
  onTogglePinProject,
  onTogglePinChat,
  onSettings,
  onRename,
  onRemoveFromProject,
  onDeleteChat,
}: {
  api: Api;
  project: ProjectSummary;
  /** Live chats of this project, newest first. */
  chats: Conversation[];
  pinnedChats: Id[];
  projectPinned: boolean;
  /** A chat model is available. */
  ready: boolean;
  onConnect: () => void;
  /** Starts a chat in this project with the text; resolves false when it couldn't. */
  onStart: (text: string) => Promise<boolean>;
  onOpenChat: (id: Id) => void;
  onTogglePinProject: () => void;
  onTogglePinChat: (c: Conversation) => Promise<boolean>;
  onSettings: (target?: SettingsTarget) => void;
  onRename: (c: Conversation, title: string) => Promise<void>;
  onRemoveFromProject: (c: Conversation) => void;
  onDeleteChat: (c: Conversation) => void;
}) {
  const t = useT("projects");
  const headingRef = useRef<HTMLHeadingElement>(null);
  const [showAll, setShowAll] = useState(false);
  const [summary, setSummary] = useState<Summary>({ kind: "loading" });
  const filesKey = `${project.id}:${project.files}`;
  // Pinning moves a chat to the other list and remounts its row: focus follows the chat, and a
  // polite line says what happened.
  const [pinNote, setPinNote] = useState("");
  const refocus = useRef<Id | null>(null);
  useEffect(() => {
    const id = refocus.current;
    if (id === null) return;
    refocus.current = null;
    const c = chats.find((x) => x.id === id);
    if (c !== undefined) setPinNote(pinnedChats.includes(id) ? t("projects-pinned-note", { name: c.title }) : t("projects-unpinned-note", { name: c.title }));
    document.querySelector<HTMLElement>(`[data-chat-id="${id}"]`)?.focus();
  }, [pinnedChats]);

  // A project opened: its name is the first thing read (the view changed).
  useEffect(() => {
    setShowAll(false);
    headingRef.current?.focus();
  }, [project.id]);

  useEffect(() => {
    let live = true;
    setSummary({ kind: "loading" });
    Promise.all([api.listProjectFiles(project.id), api.listDefinitions(project.id)])
      .then(([files, defs]) => {
        if (!live) return;
        const d = defs.definitions;
        setSummary({
          kind: "ready",
          files,
          terms: d.filter((x) => x.kind === "term").length,
          metrics: d.filter((x) => x.kind === "metric").length,
          joins: d.filter((x) => x.kind === "join").length,
          drafts: d.filter((x) => x.status === "draft").length,
        });
      })
      .catch((e: unknown) => {
        if (live) setSummary({ kind: "error", message: errorMessage(e) });
      });
    return () => {
      live = false;
    };
    // The summary follows the project's files; definitions change only on the settings page.
  }, [api, filesKey]);

  const pinned = chats.filter((c) => pinnedChats.includes(c.id));
  const rest = chats.filter((c) => !pinnedChats.includes(c.id));
  const restShown = showAll ? rest : rest.slice(0, RECENT_SHOWN);

  const rows = (list: Conversation[]) => (
    <ul className="project-chats">
      {list.map((c) => (
        <ChatItem
          key={c.id}
          c={c}
          pinned={pinnedChats.includes(c.id)}
          onOpen={onOpenChat}
          onTogglePin={(x) => {
            refocus.current = x.id;
            void onTogglePinChat(x).then((ok) => {
              // A failed pin changes nothing, so no later change may pull focus here.
              if (!ok && refocus.current === x.id) refocus.current = null;
            });
          }}
          onRename={onRename}
          onRemove={onRemoveFromProject}
          onDelete={onDeleteChat}
        />
      ))}
    </ul>
  );

  return (
    <section className="settings" aria-labelledby="project-home-h">
      <div className="project-home" data-testid="project-view">
        <div className="project-head">
          <div className="project-home-title">
            <Folder {...ICON} aria-hidden="true" />
            <h1 id="project-home-h" className="project-title" ref={headingRef} tabIndex={-1}>
              {project.name}
            </h1>
          </div>
          <div className="project-home-actions">
            <Button
              icon={<Pin {...ICON} aria-hidden="true" />}
              aria-pressed={projectPinned}
              className={projectPinned ? "pin-toggle is-pinned" : "pin-toggle"}
              onClick={onTogglePinProject}
            >
              {t("projects-pin-to-sidebar")}
            </Button>
            <Button icon={<Settings {...ICON} aria-hidden="true" />} onClick={() => onSettings()}>
              {t("projects-settings-button")}
            </Button>
          </div>
        </div>

        <div className="project-home-body">
          <div className="project-home-main">
            <HomeComposer name={project.name} ready={ready} onConnect={onConnect} onStart={onStart} />

            <div className="project-chats-region" data-testid="project-chats">
              <span className="dn-visually-hidden" role="status">
                {pinNote}
              </span>
              {chats.length === 0 ? (
                <p className="dn-help project-empty">
                  {t("projects-no-chats")}
                </p>
              ) : (
                <>
                  {pinned.length > 0 && (
                    <>
                      <h2 className="project-group">{t("projects-chats-pinned")}</h2>
                      {rows(pinned)}
                    </>
                  )}
                  {rest.length > 0 && (
                    <>
                      <h2 className="project-group">{pinned.length > 0 ? t("projects-chats-recent") : t("projects-chats-all")}</h2>
                      {rows(restShown)}
                      {rest.length > RECENT_SHOWN && (
                        <Button variant="ghost" size="sm" onClick={() => setShowAll((v) => !v)}>
                          {showAll ? t("projects-show-fewer") : t("projects-show-all", counted(t, chats.length))}
                        </Button>
                      )}
                    </>
                  )}
                </>
              )}
            </div>
          </div>

          <aside className="card project-summary" aria-labelledby="project-summary-h">
            <h2 id="project-summary-h">{t("projects-summary-title")}</h2>
            <SummaryRow
              title={t("projects-summary-instructions")}
              value={
                project.instructions.trim() === ""
                  ? t("projects-instructions-none")
                  : project.instructions.trim().length > EXCERPT_MAX
                    ? `${project.instructions.trim().slice(0, EXCERPT_MAX).trimEnd()}…`
                    : project.instructions.trim()
              }
              action={project.instructions.trim() === "" ? t("projects-add-instructions") : t("projects-edit-instructions")}
              onAction={() => onSettings("details")}
            />
            <SummaryRow
              title={t("projects-summary-files")}
              value={
                summary.kind === "ready"
                  ? summary.files.length === 0
                    ? t("projects-files-none")
                    : t("projects-files-summary", {
                        ...counted(t, summary.files.length),
                        size: formatBytes(summary.files.reduce((n, f) => n + f.size, 0)),
                      })
                  : summary.kind === "error"
                    ? t("projects-summary-failed")
                    : t("projects-summary-loading")
              }
              action={summary.kind === "ready" && summary.files.length === 0 ? t("projects-add-files-first") : t("projects-manage-files")}
              onAction={() => onSettings("files")}
            />
            <SummaryRow
              title={t("projects-summary-definitions")}
              value={
                summary.kind === "ready"
                  ? summary.terms + summary.metrics + summary.joins === 0
                    ? t("projects-definitions-none")
                    : [
                        t("projects-count-terms", counted(t, summary.terms)),
                        t("projects-count-metrics", counted(t, summary.metrics)),
                        t("projects-count-joins", counted(t, summary.joins)),
                        ...(summary.drafts > 0 ? [t("projects-count-drafts", counted(t, summary.drafts))] : []),
                      ].join(" · ")
                  : summary.kind === "error"
                    ? t("projects-summary-failed")
                    : t("projects-summary-loading")
              }
              action={
                summary.kind === "ready" && summary.terms + summary.metrics + summary.joins === 0
                  ? t("projects-add-definitions")
                  : t("projects-manage-definitions")
              }
              onAction={() => onSettings("definitions")}
            />
          </aside>
        </div>
      </div>
    </section>
  );
}

function SummaryRow({
  title,
  value,
  action,
  onAction,
}: {
  title: string;
  value: string;
  action: string;
  onAction: () => void;
}) {
  return (
    <div className="project-summary-row">
      <h3>{title}</h3>
      <p className="dn-help">{value}</p>
      <Button variant="ghost" size="sm" onClick={onAction}>
        {action}
      </Button>
    </div>
  );
}

/** The box that starts a chat in the project: Enter sends, and the chat opens. */
function HomeComposer({
  name,
  ready,
  onConnect,
  onStart,
}: {
  name: string;
  ready: boolean;
  onConnect: () => void;
  onStart: (text: string) => Promise<boolean>;
}) {
  const t = useT("projects");
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const inputId = useId();
  const hintId = useId();

  const submit = async () => {
    const typed = text.trim();
    if (typed === "" || sending || !ready) return;
    setSending(true);
    const ok = await onStart(typed);
    // The chat opened and this page is gone; when it failed the text stays to send again.
    if (!ok) setSending(false);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void submit();
    }
  };

  return (
    <form
      className={`composer project-composer${ready ? "" : " is-disabled"}`}
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <label htmlFor={inputId} className="dn-visually-hidden">
        {t("projects-message-label")}
      </label>
      <textarea
        id={inputId}
        data-testid="project-composer-input"
        value={text}
        rows={Math.min(8, Math.max(2, text.split("\n").length))}
        placeholder={ready ? t("projects-composer-placeholder", { name }) : t("projects-composer-no-model")}
        disabled={!ready}
        aria-describedby={hintId}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
      />
      <div className="composer-bar">
        <span id={hintId} className="composer-hint">
          {t("projects-composer-hint")}
        </span>
        {ready ? (
          <IconButton
            label={t("projects-send")}
            shortcut={ENTER}
            className="composer-send"
            type="submit"
            disabled={text.trim() === "" || sending}
            aria-busy={sending || undefined}
          >
            <ArrowUp {...ICON} aria-hidden="true" />
          </IconButton>
        ) : (
          <Button variant="primary" size="sm" onClick={onConnect}>
            {t("projects-connect-model")}
          </Button>
        )}
      </div>
    </form>
  );
}

const TITLE_MAX = 200;

// i18n-ok: the name printed on the Enter key
const ENTER = "Enter";

/** A chat of the project: opens it; its menu pins, renames, takes it out of the project or deletes it. */
function ChatItem({
  c,
  pinned,
  onOpen,
  onTogglePin,
  onRename,
  onRemove,
  onDelete,
}: {
  c: Conversation;
  pinned: boolean;
  onOpen: (id: Id) => void;
  onTogglePin: (c: Conversation) => void;
  onRename: (c: Conversation, title: string) => Promise<void>;
  onRemove: (c: Conversation) => void;
  onDelete: (c: Conversation) => void;
}) {
  const t = useT("projects");
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState(c.title);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const openRef = useRef<HTMLButtonElement>(null);
  // Focus goes back to the row once it is rendered again: the field replaces it while renaming.
  const [backToRow, setBackToRow] = useState(false);
  const errorId = useId();

  useEffect(() => {
    if (renaming) inputRef.current?.select();
  }, [renaming]);

  useEffect(() => {
    if (renaming || !backToRow) return;
    openRef.current?.focus();
    setBackToRow(false);
  }, [renaming, backToRow]);

  const stop = () => {
    setRenaming(false);
    setError(null);
    setBackToRow(true);
  };
  const save = async () => {
    const title = draft.trim();
    if (title === c.title) return stop();
    if (title === "" || title.length > TITLE_MAX) {
      setError(t("projects-chat-name-invalid", { max: t.num(TITLE_MAX) }));
      return;
    }
    setSaving(true);
    try {
      await onRename(c, title);
      stop();
    } catch (e) {
      setError(t("projects-chat-rename-error", { reason: errorMessage(e) }));
    } finally {
      setSaving(false);
    }
  };

  if (renaming) {
    return (
      <li className="project-chat-row">
        <form
          className="conv-rename"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <input
            ref={inputRef}
            aria-label={t("projects-chat-name-label")}
            value={draft}
            maxLength={TITLE_MAX + 1}
            disabled={saving}
            aria-invalid={error !== null || undefined}
            aria-describedby={error !== null ? errorId : undefined}
            onChange={(e) => {
              setDraft(e.target.value);
              setError(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                setDraft(c.title);
                stop();
              }
            }}
            onBlur={() => {
              if (!saving && error === null) void save();
            }}
          />
          {error !== null && (
            <span id={errorId} className="dn-field-error conv-rename-error" role="alert">
              {error}
            </span>
          )}
        </form>
      </li>
    );
  }

  return (
    <li className="project-chat-row" data-testid="project-chat">
      <button ref={openRef} type="button" className="project-chat" data-chat-id={c.id} onClick={() => onOpen(c.id)} title={c.title}>
        <span className="project-chat-title">{c.title}</span>
        <span className="dn-help">{whenIn(t, c.updated_at)}</span>
      </button>
      <DropdownMenu
        label={t("projects-chat-more-actions", { title: c.title })}
        triggerClassName="conv-menu"
        trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
        entries={[
          {
            kind: "item",
            label: pinned ? t("projects-chat-unpin") : t("projects-chat-pin"),
            icon: pinned ? <PinOff {...ICON} aria-hidden="true" /> : <Pin {...ICON} aria-hidden="true" />,
            failure: pinned ? t("projects-chat-unpin-failed") : t("projects-chat-pin-failed"),
            run: () => onTogglePin(c),
          },
          {
            kind: "item",
            label: t("projects-chat-rename"),
            icon: <Pencil {...ICON} aria-hidden="true" />,
            failure: t("projects-chat-rename-failed"),
            run: () => {
              setDraft(c.title);
              setRenaming(true);
            },
            focusAfter: () => inputRef.current,
          },
          {
            kind: "item",
            label: t("projects-chat-remove"),
            icon: <FolderInput {...ICON} aria-hidden="true" />,
            failure: t("projects-chat-remove-failed"),
            run: () => onRemove(c),
          },
          { kind: "separator" },
          {
            kind: "item",
            label: t("projects-chat-delete"),
            icon: <Trash2 {...ICON} aria-hidden="true" />,
            danger: true,
            failure: t("projects-chat-delete-failed"),
            run: () => onDelete(c),
          },
        ]}
      />
    </li>
  );
}

