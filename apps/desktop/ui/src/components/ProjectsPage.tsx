import { Folder, FolderPlus, MoreHorizontal, Pin, Search, Settings, Trash2 } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { Conversation, Id, ProjectSummary } from "../ipc/types";
import { DropdownMenu } from "./DropdownMenu";
import { Button, EmptyState, ICON, IconButton, InlineMessage, SEARCH_INPUT, Skeleton } from "./primitives";
import { activityByProject, whenText } from "./projectActivity";
import type { ListState } from "./Sidebar";

type Sort = "recent" | "name" | "created";

const SORTS: { value: Sort; label: string }[] = [
  { value: "recent", label: "Recent activity" },
  { value: "name", label: "Name" },
  { value: "created", label: "Date created" },
];

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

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
    if (p !== undefined) setPinNote(`${pinned.includes(id) ? "Pinned" : "Unpinned"} ${p.name}`);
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
            Projects
          </h1>
          <Button variant="primary" icon={<FolderPlus {...ICON} aria-hidden="true" />} onClick={onNew}>
            New project
          </Button>
        </div>

        {state.kind === "loading" && (
          <ul className="project-list" aria-busy="true" aria-label="Loading projects">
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
                Retry
              </Button>
            }
          >
            Couldn't load projects. {state.message}
          </InlineMessage>
        )}
        {state.kind === "ready" && projects.length === 0 && (
          <EmptyState
            title="No projects yet"
            action={
              <Button variant="primary" icon={<FolderPlus {...ICON} aria-hidden="true" />} onClick={onNew}>
                New project
              </Button>
            }
          >
            A project keeps related chats together, with files and instructions that apply to every chat in it.
          </EmptyState>
        )}

        {state.kind === "ready" && projects.length > 0 && (
          <>
            <div className="projects-tools">
              <div className="dn-field projects-search">
                <label htmlFor={searchId}>Search projects</label>
                <div className="projects-search-box">
                  <Search {...ICON} aria-hidden="true" />
                  <input
                    id={searchId}
                    type="search"
                    {...SEARCH_INPUT}
                    value={query}
                    placeholder="Name or instructions"
                    onChange={(e) => setQuery(e.target.value)}
                  />
                </div>
              </div>
              <div className="dn-field">
                <label htmlFor={sortId}>Sort by</label>
                <select id={sortId} className="dn-select" value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
                  {SORTS.map((s) => (
                    <option key={s.value} value={s.value}>
                      {s.label}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            <span className="dn-visually-hidden" role="status">
              {pinNote}
            </span>
            <p className="dn-help" role="status">
              {searching ? `${shown} of ${plural(projects.length, "project")}` : plural(projects.length, "project")}
            </p>

            {shown === 0 && (
              <EmptyState
                title={`No projects match “${query.trim()}”`}
                action={
                  <Button onClick={() => setQuery("")}>Clear search</Button>
                }
              >
                Try part of a name, or a word from the instructions.
              </EmptyState>
            )}

            {shown > 0 && searching && (
              <ul className="project-rows" aria-label="Matching projects">
                {[...pinnedRows, ...otherRows].map(row)}
              </ul>
            )}
            {shown > 0 && !searching && (
              <>
                <h2 className="project-group" id="pinned-projects-h">
                  Pinned
                </h2>
                {pinnedRows.length === 0 ? (
                  <p className="dn-help">Nothing pinned. Pin a project to keep it in the sidebar.</p>
                ) : (
                  <ul className="project-rows" aria-labelledby="pinned-projects-h">
                    {pinnedRows.map(row)}
                  </ul>
                )}
                {otherRows.length > 0 && (
                  <>
                    <h2 className="project-group" id="other-projects-h">
                      Other projects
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
  return (
    <li className="project-row" data-testid="project-row">
      <Folder {...ICON} aria-hidden="true" />
      <div className="row-main">
        <button type="button" className="project-row-name" onClick={() => onOpen(p.id)} title={p.name}>
          {p.name}
        </button>
        <span className="dn-help">
          {plural(p.chats, "chat")} · {plural(p.files, "file")} · Active {whenText(active)}
        </span>
      </div>
      <IconButton
        size="sm"
        label={`Pin ${p.name}`}
        aria-pressed={pinned}
        data-pin-for={p.id}
        className={pinned ? "pin-toggle is-pinned" : "pin-toggle"}
        onClick={() => onTogglePin(p)}
      >
        <Pin {...ICON} aria-hidden="true" />
      </IconButton>
      <DropdownMenu
        label={`More actions for “${p.name}”`}
        trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
        entries={[
          {
            kind: "item",
            label: "Project settings",
            icon: <Settings {...ICON} aria-hidden="true" />,
            failure: "Couldn't open the project",
            run: () => onOpenSettings(p.id),
          },
          { kind: "separator" },
          {
            kind: "item",
            label: "Delete project",
            icon: <Trash2 {...ICON} aria-hidden="true" />,
            danger: true,
            failure: "Couldn't delete the project",
            run: () => onDelete(p),
          },
        ]}
      />
    </li>
  );
}
