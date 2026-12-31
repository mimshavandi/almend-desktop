import { Folder, FolderPlus, MoreHorizontal, Pin, Search, Settings, Trash2 } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { Conversation, Id, ProjectSummary } from "../ipc/types";
import { useT } from "../messages/useT";
import { DropdownMenu } from "./DropdownMenu";
import { Button, EmptyState, ICON, IconButton, InlineMessage, SEARCH_INPUT, Skeleton } from "./primitives";
import { activityByProject } from "./projectActivity";
import { counted, whenIn } from "./projectText";
import type { ListState } from "./Sidebar";

type Sort = "recent" | "name" | "created";

/**
 * Every project, found by name or instructions (#1141). Pinned projects come first and stay
 * in their group however the list is sorted; the pin is what puts a project in the sidebar.
 */
export function ProjectsPage({
  projects,
  state,
  chats,
  pinned,
  onOpen,
  onOpenSettings,
  onNew,
  onTogglePin,
  onDelete,
  onRetry,
}: {
  projects: ProjectSummary[];
  state: ListState;
  /** Every chat, for each project's last activity. */
  chats: Conversation[];
  pinned: Id[];
  onOpen: (id: Id) => void;
  onOpenSettings: (id: Id) => void;
  onNew: () => void;
  onTogglePin: (p: ProjectSummary) => Promise<boolean>;
  onDelete: (p: ProjectSummary) => void;
  onRetry: () => void;
}) {
  const t = useT("projects");
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<Sort>("recent");
  const searchId = useId();
  const sortId = useId();
  const headingRef = useRef<HTMLHeadingElement>(null);
  // Pinning moves a row to the other group, which remounts its button: focus follows the
  // project, and a polite line says what happened.
  const [pinNote, setPinNote] = useState("");
  const refocus = useRef<Id | null>(null);
  useEffect(() => headingRef.current?.focus(), []);
  useEffect(() => {
    const id = refocus.current;
    if (id === null) return;
    refocus.current = null;
    const p = projects.find((x) => x.id === id);
    if (p !== undefined) setPinNote(pinned.includes(id) ? t("projects-pinned-note", { name: p.name }) : t("projects-unpinned-note", { name: p.name }));
    document.querySelector<HTMLElement>(`[data-pin-for="${id}"]`)?.focus();
  }, [pinned]);
  const activity = useMemo(() => activityByProject(projects, chats), [projects, chats]);
  const q = query.trim().toLowerCase();
  const searching = q !== "";

  const { pinnedRows, otherRows, shown } = useMemo(() => {
    const matches = projects.filter(
      (p) => !searching || p.name.toLowerCase().includes(q) || p.instructions.toLowerCase().includes(q),
    );
    const order = (a: ProjectSummary, b: ProjectSummary) =>
      sort === "name"
        ? a.name.localeCompare(b.name, undefined, { sensitivity: "base" })
        : sort === "created"
          ? b.created_at - a.created_at
          : (activity[b.id] ?? 0) - (activity[a.id] ?? 0);
    const sorted = [...matches].sort(order);
    return {
      pinnedRows: sorted.filter((p) => pinned.includes(p.id)),
      otherRows: sorted.filter((p) => !pinned.includes(p.id)),
      shown: matches.length,
    };
  }, [projects, pinned, q, searching, sort, activity]);

  const row = (p: ProjectSummary) => (
    <ProjectRow
      key={p.id}
      p={p}
      active={activity[p.id] ?? p.updated_at}
      pinned={pinned.includes(p.id)}
      onOpen={onOpen}
      onOpenSettings={onOpenSettings}
      onTogglePin={(x) => {
        refocus.current = x.id;
        void onTogglePin(x).then((ok) => {
          // A failed pin changes nothing, so no later change may pull focus here.
          if (!ok && refocus.current === x.id) refocus.current = null;
        });
      }}
      onDelete={onDelete}
    />
  );

  return (
    <section className="settings" aria-labelledby="projects-page-h">
      <div className="settings-column project-page" data-testid="projects-page">
        <div className="project-head">
          <h1 id="projects-page-h" className="project-title" ref={headingRef} tabIndex={-1}>
            {t("projects-title")}
          </h1>
          <Button variant="primary" icon={<FolderPlus {...ICON} aria-hidden="true" />} onClick={onNew}>
            {t("projects-new")}
          </Button>
        </div>

        {state.kind === "loading" && (
          <ul className="project-list" aria-busy="true" aria-label={t("projects-loading")}>
            {[60, 45, 52].map((w) => (
              <li key={w} className="project-file">
                <Skeleton width={`${w}%`} />
              </li>
            ))}
          </ul>
        )}
        {state.kind === "error" && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={onRetry}>
                {t("projects-retry")}
              </Button>
            }
          >
            {t("projects-load-error", { reason: state.message })}
          </InlineMessage>
        )}
        {state.kind === "ready" && projects.length === 0 && (
          <EmptyState
            title={t("projects-empty-title")}
            action={
              <Button variant="primary" icon={<FolderPlus {...ICON} aria-hidden="true" />} onClick={onNew}>
                {t("projects-new")}
              </Button>
            }
          >
            {t("projects-what")}
          </EmptyState>
        )}

        {state.kind === "ready" && projects.length > 0 && (
          <>
            <div className="projects-tools">
              <div className="dn-field projects-search">
                <label htmlFor={searchId}>{t("projects-search-label")}</label>
                <div className="projects-search-box">
                  <Search {...ICON} aria-hidden="true" />
                  <input
                    id={searchId}
                    type="search"
                    {...SEARCH_INPUT}
                    value={query}
                    placeholder={t("projects-search-placeholder")}
                    onChange={(e) => setQuery(e.target.value)}
                  />
                </div>
              </div>
              <div className="dn-field">
                <label htmlFor={sortId}>{t("projects-sort-label")}</label>
                <select id={sortId} className="dn-select" value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
                  <option value="recent">{t("projects-sort-recent")}</option>
                  <option value="name">{t("projects-sort-name")}</option>
                  <option value="created">{t("projects-sort-created")}</option>
                </select>
              </div>
            </div>
            <span className="dn-visually-hidden" role="status">
              {pinNote}
            </span>
            <p className="dn-help" role="status">
              {searching
                ? t("projects-count-found", { matching: t.num(shown, { group: true }), ...counted(t, projects.length) })
                : t("projects-count", counted(t, projects.length))}
            </p>

            {shown === 0 && (
              <EmptyState
                title={t("projects-no-match", { query: query.trim() })}
                action={
                  <Button onClick={() => setQuery("")}>{t("projects-clear-search")}</Button>
                }
              >
                {t("projects-no-match-help")}
              </EmptyState>
            )}

            {shown > 0 && searching && (
              <ul className="project-rows" aria-label={t("projects-matching")}>
                {[...pinnedRows, ...otherRows].map(row)}
              </ul>
            )}
            {shown > 0 && !searching && (
              <>
                <h2 className="project-group" id="pinned-projects-h">
                  {t("projects-pinned")}
                </h2>
                {pinnedRows.length === 0 ? (
                  <p className="dn-help">{t("projects-nothing-pinned")}</p>
                ) : (
                  <ul className="project-rows" aria-labelledby="pinned-projects-h">
                    {pinnedRows.map(row)}
                  </ul>
                )}
                {otherRows.length > 0 && (
                  <>
                    <h2 className="project-group" id="other-projects-h">
                      {t("projects-other")}
                    </h2>
                    <ul className="project-rows" aria-labelledby="other-projects-h">
                      {otherRows.map(row)}
                    </ul>
                  </>
                )}
              </>
            )}
          </>
        )}
      </div>
    </section>
  );
}

function ProjectRow({
  p,
  active,
  pinned,
  onOpen,
  onOpenSettings,
  onTogglePin,
  onDelete,
}: {
  p: ProjectSummary;
  active: number;
  pinned: boolean;
  onOpen: (id: Id) => void;
  onOpenSettings: (id: Id) => void;
  onTogglePin: (p: ProjectSummary) => void | Promise<boolean>;
  onDelete: (p: ProjectSummary) => void;
}) {
  const t = useT("projects");
  return (
    <li className="project-row" data-testid="project-row">
      <Folder {...ICON} aria-hidden="true" />
      <div className="row-main">
        <button type="button" className="project-row-name" onClick={() => onOpen(p.id)} title={p.name}>
          {p.name}
        </button>
        <span className="dn-help">
          {t("projects-row-line", { chats: t("projects-count-chats", counted(t, p.chats)), files: t("projects-count-files", counted(t, p.files)), when: whenIn(t, active) })}
        </span>
      </div>
      <IconButton
        size="sm"
        label={t("projects-pin-label", { name: p.name })}
        aria-pressed={pinned}
        data-pin-for={p.id}
        className={pinned ? "pin-toggle is-pinned" : "pin-toggle"}
        onClick={() => onTogglePin(p)}
      >
        <Pin {...ICON} aria-hidden="true" />
      </IconButton>
      <DropdownMenu
        label={t("projects-more-actions", { name: p.name })}
        trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
        entries={[
          {
            kind: "item",
            label: t("projects-menu-settings"),
            icon: <Settings {...ICON} aria-hidden="true" />,
            failure: t("projects-menu-settings-failed"),
            run: () => onOpenSettings(p.id),
          },
          { kind: "separator" },
          {
            kind: "item",
            label: t("projects-menu-delete"),
            icon: <Trash2 {...ICON} aria-hidden="true" />,
            danger: true,
            failure: t("projects-menu-delete-failed"),
            run: () => onDelete(p),
          },
        ]}
      />
    </li>
  );
}
