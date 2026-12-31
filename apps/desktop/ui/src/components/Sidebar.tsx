import { Folder, FolderOpen, LayoutTemplate, MessageSquarePlus, MoreHorizontal, Search, Settings, VenetianMask } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { errorMessage, type AddonViewSummary, type Conversation, type Id, type ProjectSummary } from "../ipc/types";
import { mod } from "../platform";
import { useT } from "../messages/useT";
import { chatMenuEntries, TITLE_MAX, titleError } from "./chatMenu";
import { DropdownMenu } from "./DropdownMenu";
import { Button, EmptyState, ICON, InlineMessage, Skeleton } from "./primitives";
import { GettingStarted } from "../tour/GettingStarted";

export type ListState = { kind: "loading" } | { kind: "ready" } | { kind: "error"; message: string };

interface Props {
  conversations: Conversation[];
  state: ListState;
  activeId: Id | null;
  projects: ProjectSummary[];
  projectsState: ListState;
  /** Pinned projects (#1141): the only ones the sidebar lists. */
  pinnedProjects: Id[];
  /** Pinned chats, newest pinned first: listed under Pinned, not under Recent. */
  pinnedChats: Id[];
  /** Pins or unpins a chat (the chat menu's Pin / Unpin). */
  onTogglePinChat: (c: Conversation) => Promise<boolean>;
  /** The open project page ("new" while creating one), if any. */
  activeProject: Id | "new" | null;
  /** The Projects page is open. */
  projectsOpen: boolean;
  /** Opens the search dialog (⌘K). */
  onSearch: () => void;
  onOpenProjects: () => void;
  /** The Artifacts page is open. */
  artifactsOpen: boolean;
  onOpenArtifacts: () => void;
  onOpenProject: (id: Id) => void;
  onRetryProjects: () => void;
  /** Add-on views that have their own sidebar entry, and the one open (ADR-0013 §9.3). */
  addonViews?: AddonViewSummary[];
  activeAddonView?: { addon: string; view: string } | null;
  onOpenAddonView?: (addon: string, view: string) => void;
  /** Settings is open (any page). */
  settingsOpen: boolean;
  onNew: () => void;
  /** Starts an incognito chat (after the one-time note). */
  onNewIncognito: () => void;
  onOpen: (id: Id) => void;
  onDelete: (c: Conversation) => void;
  onExport: (c: Conversation) => void | Promise<void>;
  /** Moves a chat into a project, or out of one with `null` (with Undo). */
  onMove: (c: Conversation, projectId: Id | null) => Promise<void>;
  /** Renames a chat; rejects with the reason if it couldn't be saved. */
  onRename: (c: Conversation, title: string) => Promise<void>;
  /** Opens a new project; the chat moves into it once it is created. */
  onNewProject?: ((c: Conversation) => void) | undefined;
  onRetry: () => void;
  /** Opens Settings on the page used last. */
  onSettings: () => void;
}

export function Sidebar(p: Props) {
  const t = useT("sidebar");
  // The pinned projects, by name: only those, so the list matches its heading.
  const shownProjects = p.projects
    .filter((x) => p.pinnedProjects.includes(x.id))
    .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  // Pinning moves a chat's row to the other list, which remounts it: focus follows the chat, and a
  // polite line says what happened (as on a project's home).
  const refocus = useRef<Id | null>(null);
  const [pinNote, setPinNote] = useState("");
  useEffect(() => {
    const id = refocus.current;
    if (id === null) return;
    refocus.current = null;
    const c = p.conversations.find((x) => x.id === id);
    if (c !== undefined) setPinNote(t(p.pinnedChats.includes(id) ? "pinned-said" : "unpinned-said", { title: c.title }));
    document.querySelector<HTMLElement>(`[data-conversation-id="${id}"]`)?.focus();
  }, [p.pinnedChats]); // eslint-disable-line react-hooks/exhaustive-deps
  const togglePinChat = async (c: Conversation) => {
    refocus.current = c.id;
    // A pin that failed changes nothing: no row moves, so nothing to follow.
    if (!(await p.onTogglePinChat(c))) refocus.current = null;
  };
  // The pinned chats, newest pinned first; the rest are Recent.
  const shownChats = p.pinnedChats.flatMap((id) => p.conversations.find((c) => c.id === id) ?? []);
  const recent = p.conversations.filter((c) => !p.pinnedChats.includes(c.id));
  // The section is hidden while nothing is pinned (and while the projects load there is no project to show).
  const pinnedShown = p.projectsState.kind === "error" || shownProjects.length + shownChats.length > 0;
  // A project page that has no row in the list (not pinned, or still being made) keeps the
  // page you are on in the navigation by marking Projects as the current entry.
  const projectsCurrent =
    p.projectsOpen || (p.activeProject !== null && (p.activeProject === "new" || !p.pinnedProjects.includes(p.activeProject)));
  return (
    <nav className="sidebar" aria-label={t("sidebar-label")}>
      <button
        type="button"
        className="nav nav-new"
        onClick={p.onNew}
        aria-keyshortcuts={`${mod}N`}
        data-testid="new-chat"
      >
        <MessageSquarePlus {...ICON} aria-hidden="true" />
        {t("new-chat")}
        <kbd>{mod}N</kbd>
      </button>

      <button type="button" className="nav" onClick={p.onNewIncognito} data-testid="new-incognito-chat">
        <VenetianMask {...ICON} aria-hidden="true" />
        {t("incognito-chat")}
      </button>

      <button
        type="button"
        className="nav"
        onClick={p.onSearch}
        aria-keyshortcuts={`${mod}K`}
        aria-haspopup="dialog"
        data-testid="open-search"
      >
        <Search {...ICON} aria-hidden="true" />
        {t("search")}
        <kbd>{mod}K</kbd>
      </button>

      <button
        type="button"
        className={projectsCurrent ? "nav active" : "nav"}
        aria-current={projectsCurrent ? "page" : undefined}
        onClick={p.onOpenProjects}
        data-testid="open-projects"
        data-tour="projects"
      >
        <FolderOpen {...ICON} aria-hidden="true" />
        {t("projects")}
      </button>

      <button
        type="button"
        className={p.artifactsOpen ? "nav active" : "nav"}
        aria-current={p.artifactsOpen ? "page" : undefined}
        onClick={p.onOpenArtifacts}
        data-testid="open-artifacts"
      >
        <LayoutTemplate {...ICON} aria-hidden="true" />
        {t("artifacts")}
      </button>

      <span className="dn-visually-hidden" role="status">
        {pinNote}
      </span>
      <div className="conv-scroll">
        {pinnedShown && (
          <>
            <h2 className="group" id="pinned-h">
              {t("pinned-heading")}
            </h2>
            {p.projectsState.kind === "error" && (
              <InlineMessage
                tone="error"
                action={
                  <Button size="sm" onClick={p.onRetryProjects}>
                    {t("retry")}
                  </Button>
                }
              >
                {t("projects-load-failed", { reason: p.projectsState.message })}
              </InlineMessage>
            )}
            {shownProjects.length + shownChats.length > 0 && (
              <ul className="conv-list" aria-labelledby="pinned-h">
                {shownProjects.map((x) => {
                  const active = x.id === p.activeProject;
                  return (
                    <li key={x.id} className={active ? "conv active" : "conv"}>
                      <button
                        type="button"
                        className="conv-open project-open"
                        data-testid="project-item"
                        aria-current={active ? "page" : undefined}
                        onClick={() => p.onOpenProject(x.id)}
                        title={x.name}
                      >
                        <Folder {...ICON} aria-hidden="true" />
                        <span className="project-open-name">{x.name}</span>
                      </button>
                    </li>
                  );
                })}
                {shownChats.map((c) => (
                  <ChatRow
                    key={c.id}
                    c={c}
                    active={c.id === p.activeId}
                    pinned
                    projects={p.projects}
                    projectName={p.projects.find((x) => x.id === c.project_id)?.name ?? null}
                    onOpen={p.onOpen}
                    onDelete={p.onDelete}
                    onExport={p.onExport}
                    onMove={p.onMove}
                    onRename={p.onRename}
                    onNewProject={p.onNewProject}
                    onTogglePin={togglePinChat}
                  />
                ))}
              </ul>
            )}
          </>
        )}

        <h2 className="group" id="recent-h">
          {t("recent-heading")}
        </h2>
        {p.state.kind === "loading" && (
          <ul className="conv-list" aria-busy="true" aria-label={t("chats-loading")}>
            {[70, 55, 80, 45].map((w) => (
              <li key={w} className="conv conv-skeleton">
                <Skeleton width={`${w}%`} />
              </li>
            ))}
          </ul>
        )}
        {p.state.kind === "error" && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={p.onRetry}>
                {t("retry")}
              </Button>
            }
          >
            {t("chats-load-failed", { reason: p.state.message })}
          </InlineMessage>
        )}
        {p.state.kind === "ready" && p.conversations.length === 0 && (
          <EmptyState title={t("no-chats-title")}>{t("no-chats-text")}</EmptyState>
        )}
        {p.state.kind === "ready" && p.conversations.length > 0 && recent.length > 0 && (
          <ul className="conv-list" aria-labelledby="recent-h">
            {recent.map((c) => (
              <ChatRow
                key={c.id}
                c={c}
                active={c.id === p.activeId}
                pinned={false}
                onTogglePin={togglePinChat}
                projects={p.projects}
                projectName={p.projects.find((x) => x.id === c.project_id)?.name ?? null}
                onOpen={p.onOpen}
                onDelete={p.onDelete}
                onExport={p.onExport}
                onMove={p.onMove}
                onRename={p.onRename}
                onNewProject={p.onNewProject}
              />
            ))}
          </ul>
        )}

        {(p.addonViews ?? []).length > 0 && (
          <>
            <h2 className="group" id="addon-views-h">
              {t("addons-heading")}
            </h2>
            <ul className="conv-list" aria-labelledby="addon-views-h">
              {(p.addonViews ?? []).map((v) => {
                const active = p.activeAddonView?.addon === v.addon && p.activeAddonView.view === v.view;
                return (
                  <li key={`${v.addon}/${v.view}`} className={active ? "conv active" : "conv"}>
                    <button
                      type="button"
                      className="conv-open"
                      data-testid="addon-view-item"
                      aria-current={active ? "page" : undefined}
                      onClick={() => p.onOpenAddonView?.(v.addon, v.view)}
                      title={t("addon-view-tip", { title: v.title, addon: v.addon_name })}
                    >
                      {v.title}
                      <span className="dn-help"> · {v.addon_name}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </div>

      <GettingStarted />

      <div className="sidebar-foot">
        <button
          type="button"
          className={p.settingsOpen ? "nav active" : "nav"}
          aria-current={p.settingsOpen ? "page" : undefined}
          onClick={() => p.onSettings()}
          data-testid="open-settings"
          aria-keyshortcuts={`${mod},`}
        >
          <Settings {...ICON} aria-hidden="true" />
          {t("settings")}
          <kbd>{mod},</kbd>
        </button>
      </div>
    </nav>
  );
}

/** A chat in the sidebar, with its menu (ChatMenu): rename (inline), move to project, delete (#166). */
function ChatRow({
  c,
  active,
  projects,
  projectName,
  onOpen,
  onDelete,
  onExport,
  onMove,
  onRename,
  onNewProject,
  pinned,
  onTogglePin,
}: {
  c: Conversation;
  active: boolean;
  pinned: boolean;
  onTogglePin: (c: Conversation) => Promise<void>;
  projects: ProjectSummary[];
  /** The chat's project, shown quietly after its title. */
  projectName: string | null;
  onOpen: (id: Id) => void;
  onDelete: (c: Conversation) => void;
  onExport: (c: Conversation) => void | Promise<void>;
  onMove: (c: Conversation, projectId: Id | null) => Promise<void>;
  onRename: (c: Conversation, title: string) => Promise<void>;
  onNewProject?: ((c: Conversation) => void) | undefined;
}) {
  const t = useT("sidebar");
  const tc = useT("chat");
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState(c.title);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const openRef = useRef<HTMLButtonElement>(null);
  const errorId = `rename-${c.id}-error`;

  useEffect(() => {
    if (renaming) inputRef.current?.select();
  }, [renaming]);

  const stop = () => {
    setRenaming(false);
    setError(null);
    // Focus back on the row, whose name is now the (new) title.
    requestAnimationFrame(() => openRef.current?.focus());
  };

  const save = async () => {
    const name = draft.trim();
    if (name === c.title) return stop();
    const invalid = titleError(name, tc);
    if (invalid !== null) {
      setError(invalid);
      return;
    }
    setSaving(true);
    try {
      await onRename(c, name);
      stop();
    } catch (e) {
      // The text stays, so nothing typed is lost.
      setError(tc("rename-failed-reason", { reason: errorMessage(e) }));
    } finally {
      setSaving(false);
    }
  };

  if (renaming) {
    return (
      <li className={active ? "conv active" : "conv"}>
        <form
          className="conv-rename"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <input
            ref={inputRef}
            aria-label={tc("chat-name-label")}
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
    <li className={active ? "conv active" : "conv"}>
      <button
        ref={openRef}
        type="button"
        className="conv-open"
        data-testid="conversation-item"
        data-conversation-id={c.id}
        aria-current={active ? "page" : undefined}
        onClick={() => onOpen(c.id)}
        title={projectName === null ? c.title : `${c.title} · ${projectName}`}
      >
        {c.incognito && (
          <>
            <VenetianMask {...ICON} aria-hidden="true" className="conv-incognito" />
            <span className="dn-visually-hidden">{t("incognito-prefix")}</span>
          </>
        )}
        <span className="conv-title">{c.title}</span>
        {projectName !== null && <span className="conv-tag">· {projectName}</span>}
      </button>
      <DropdownMenu
        label={tc("chat-actions-label", { title: c.title })}
        triggerClassName="conv-menu"
        testId="conversation-menu"
        trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
        entries={chatMenuEntries(tc, {
          projects,
          projectId: c.project_id,
          onRename: () => {
            setDraft(c.title);
            setRenaming(true);
          },
          renameField: () => inputRef.current,
          onMove: (pid) => onMove(c, pid),
          onNewProject: onNewProject === undefined ? undefined : () => onNewProject(c),
          onExport: () => onExport(c),
          onDelete: () => onDelete(c),
          incognito: c.incognito,
          pin: { pinned, onToggle: () => onTogglePin(c) },
          // The row goes; focus moves to New chat rather than being lost.
          afterDelete: () => document.querySelector<HTMLElement>('[data-testid="new-chat"]'),
        })}
      />
    </li>
  );
}
