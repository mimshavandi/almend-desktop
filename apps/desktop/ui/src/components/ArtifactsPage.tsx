// The Artifacts library (Design System ArtifactLibrary): every artifact of every chat on one
// page, found by title, filtered by type and project, as cards or as a list. The rows carry no
// contents; nothing of an artifact runs or is drawn here, only its type and a plain-text excerpt.

import {
  Code2,
  FileText,
  Globe,
  LayoutGrid,
  LayoutTemplate,
  List,
  MessageSquarePlus,
  MoreHorizontal,
  Network,
  Pencil,
  Image as ImageIcon,
  Search,
  Trash2,
} from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type ArtifactType,
  type Id,
  type LibraryKind,
  type LibraryPage,
  type LibraryQuery,
  type LibraryRow,
  type LibrarySort,
  type ProjectSummary,
} from "../ipc/types";
import { typeLabel } from "./ArtifactPane";
import { Dialog } from "./Dialog";
import { DropdownMenu } from "./DropdownMenu";
import { Badge, Button, EmptyState, ICON, IconButton, InlineMessage, SEARCH_INPUT, Skeleton, TextField } from "./primitives";
import { whenText } from "./projectActivity";
import { useToast } from "./toast";

type Methods = "listAllArtifacts" | "getArtifact" | "renameArtifact" | "deleteArtifact" | "restoreArtifact" | "exportArtifact";
export type ArtifactsApi = Pick<Api, Methods>;

const SORTS: { value: LibrarySort; label: string }[] = [
  { value: "recent", label: "Recent activity" },
  { value: "name", label: "Name" },
  { value: "created", label: "Date created" },
];

/** What "Type" offers; each names the kinds it lists. */
const TYPES: { value: string; label: string; kinds: LibraryKind[] }[] = [
  { value: "all", label: "All types", kinds: [] },
  { value: "html", label: "Web page", kinds: ["html"] },
  { value: "react", label: "App", kinds: ["react"] },
  { value: "svg", label: "Drawing", kinds: ["svg"] },
  { value: "mermaid", label: "Diagram", kinds: ["mermaid"] },
  { value: "document", label: "Document", kinds: ["markdown", "doc"] },
  { value: "slides", label: "Slides", kinds: ["slides"] },
  { value: "code", label: "Code", kinds: ["code"] },
];

/** The longest name an artifact may have (the same as a chat's). */
const NAME_MAX = 200;
const PAGE = 50;
/** The most a page may hold (the store's limit). */
const MAX_PAGE = 100;
const VIEW_PREF = "dn.artifacts.library.view";

type View = "grid" | "list";

function readView(): View {
  try {
    return localStorage.getItem(VIEW_PREF) === "list" ? "list" : "grid";
  } catch {
    return "grid";
  }
}

function typeIcon(t: ArtifactType): ReactNode {
  switch (t.kind) {
    case "html":
      return <Globe {...ICON} aria-hidden="true" />;
    case "react":
      return <LayoutTemplate {...ICON} aria-hidden="true" />;
    case "svg":
      return <ImageIcon {...ICON} aria-hidden="true" />;
    case "mermaid":
      return <Network {...ICON} aria-hidden="true" />;
    case "code":
      return <Code2 {...ICON} aria-hidden="true" />;
    default:
      return <FileText {...ICON} aria-hidden="true" />;
  }
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** "Thesis · Literature review", or just the chat's title when it is in no project. */
const origin = (r: LibraryRow) => (r.project_name === null ? r.chat_title : `${r.project_name} · ${r.chat_title}`);

const changed = (r: LibraryRow) => {
  const at = Date.parse(r.updated_at);
  return Number.isNaN(at) ? `v${r.latest_n}` : `Updated ${whenText(at)} · v${r.latest_n}`;
};

export function ArtifactsPage({
  api,
  projects,
  onOpen,
  onGoToChat,
  onNewChat,
  onChanged,
}: {
  api: ArtifactsApi;
  projects: ProjectSummary[];
  /** Shows the artifact in its chat's pane. */
  onOpen: (r: LibraryRow) => void;
  onGoToChat: (r: LibraryRow) => void;
  onNewChat: () => void;
  /** An artifact was renamed, deleted or brought back: the chat showing it may need to know. */
  onChanged: (conversationId: Id) => void;
}) {
  const toast = useToast();
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [type, setType] = useState("all");
  const [project, setProject] = useState("all");
  const [sort, setSort] = useState<LibrarySort>("recent");
  const [view, setView] = useState<View>(readView);
  const [rows, setRows] = useState<LibraryRow[]>([]);
  const [counts, setCounts] = useState({ total: 0, unfiltered: 0 });
  const [next, setNext] = useState<string | null>(null);
  const [state, setState] = useState<{ kind: "loading" } | { kind: "ready" } | { kind: "error"; message: string }>({ kind: "loading" });
  const [more, setMore] = useState<"idle" | "loading">("idle");
  // A reload that failed after the page had loaded: said above the list, the filters stay.
  const [reloadError, setReloadError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [renaming, setRenaming] = useState<LibraryRow | null>(null);
  const [note, setNote] = useState("");
  const headingRef = useRef<HTMLHeadingElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  // Where focus goes once a deleted card is gone: the card now at this position.
  const focusAt = useRef<number | null>(null);
  // Each card's menu button, so closing Rename gives focus back to it.
  const menuRefs = useRef(new Map<Id, { current: HTMLButtonElement | null }>());
  const menuRefFor = (id: Id) => {
    let r = menuRefs.current.get(id);
    if (r === undefined) {
      r = { current: null };
      menuRefs.current.set(id, r);
    }
    return r;
  };
  const renamed = useRef<Id | null>(null);
  const searchId = useId();
  const typeId = useId();
  const projectId = useId();
  const sortId = useId();
  // Only the newest request may fill the page: a slow answer to an older filter is dropped.
  const requests = useRef(0);

  useEffect(() => headingRef.current?.focus(), []);
  // Typing waits for a pause before it asks again.
  useEffect(() => {
    const t = window.setTimeout(() => setSearch(query.trim()), 250);
    return () => window.clearTimeout(t);
  }, [query]);

  const request = useCallback(
    (cursor?: string): LibraryQuery => {
      const kinds = TYPES.find((t) => t.value === type)?.kinds ?? [];
      return {
        limit: PAGE,
        sort,
        ...(search !== "" ? { search } : {}),
        ...(kinds.length > 0 ? { kinds } : {}),
        ...(project !== "all" ? { project_id: project } : {}),
        ...(cursor !== undefined ? { cursor } : {}),
      };
    },
    [search, type, project, sort],
  );

  // `load` always asks with the filters of the moment, however long ago it was handed out (a
  // delete's reload, an Undo ten seconds later).
  const requestRef = useRef(request);
  requestRef.current = request;
  /** `keep`: ask for as many as are showing, so a delete doesn't drop what "Show more" added. */
  const load = useCallback(
    async (keep = false) => {
      const mine = ++requests.current;
      setRefreshing(true);
      setState((s) => (s.kind === "ready" ? s : { kind: "loading" }));
      try {
        const q = requestRef.current();
        if (keep) q.limit = Math.min(MAX_PAGE, Math.max(PAGE, rowsRef.current.length));
        const page: LibraryPage = await api.listAllArtifacts(q);
        if (mine !== requests.current) return;
        setRows(page.items);
        setNext(page.next_cursor);
        setCounts({ total: page.total, unfiltered: page.total_unfiltered });
        setReloadError(null);
        setState({ kind: "ready" });
        setRefreshing(false);
      } catch (e) {
        if (mine !== requests.current) return;
        setRefreshing(false);
        setState((s) => (s.kind === "ready" ? s : { kind: "error", message: errorMessage(e) }));
        setReloadError(errorMessage(e));
      }
    },
    [api],
  );
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  // A new filter, or a project that came or went, asks again.
  useEffect(() => void load(), [load, search, type, project, sort, projects]);
  // The selected project was deleted: back to all of them.
  useEffect(() => {
    if (project !== "all" && project !== "none" && !projects.some((p) => p.id === project)) setProject("all");
  }, [project, projects]);

  const loadMore = async () => {
    if (next === null || more === "loading") return;
    // Any later load makes this answer stale.
    const mine = ++requests.current;
    setMore("loading");
    try {
      const page = await api.listAllArtifacts(requestRef.current(next));
      if (mine !== requests.current) return;
      setRows((r) => [...r, ...page.items.filter((x) => !r.some((y) => y.id === x.id))]);
      setNext(page.next_cursor);
      setCounts({ total: page.total, unfiltered: page.total_unfiltered });
    } catch (e) {
      toast({ tone: "error", title: `Couldn't load more artifacts. ${errorMessage(e)}` });
    } finally {
      setMore("idle");
    }
  };

  const filtered = search !== "" || type !== "all" || project !== "all";
  const clearFilters = () => {
    setQuery("");
    setSearch("");
    setType("all");
    setProject("all");
  };
  const chooseView = (v: View) => {
    setView(v);
    try {
      localStorage.setItem(VIEW_PREF, v);
    } catch {
      // A preference only.
    }
  };

  const copy = async (r: LibraryRow) => {
    const d = await api.getArtifact(r.conversation_id, r.id);
    const text = d.versions.at(-1)?.content;
    if (text === undefined) throw new Error("It has no content yet.");
    await navigator.clipboard.writeText(text);
    toast({ tone: "success", title: `Copied “${r.title}”` });
  };
  const save = async (r: LibraryRow) => {
    const out = await api.exportArtifact(r.conversation_id, r.id, null);
    if (out.status === "saved") {
      toast({
        tone: "success",
        title: out.made_safe ? `Saved “${r.title}” as plain text, so it can't run by accident` : `Saved “${r.title}”`,
      });
    }
  };
  const remove = async (r: LibraryRow) => {
    await api.deleteArtifact(r.conversation_id, r.id);
    onChanged(r.conversation_id);
    // Gone from the page at once; focus goes to the card that takes its place.
    focusAt.current = rows.findIndex((x) => x.id === r.id);
    setRows((all) => all.filter((x) => x.id !== r.id));
    setCounts((c) => ({ total: Math.max(0, c.total - 1), unfiltered: Math.max(0, c.unfiltered - 1) }));
    toast({
      tone: "info",
      title: `Deleted “${r.title}”`,
      duration: 10_000,
      action: {
        label: "Undo",
        onAction: () => {
          void api
            .restoreArtifact(r.conversation_id, r.id)
            .then(() => {
              onChanged(r.conversation_id);
              setNote(`Restored ${r.title}`);
              return load(true);
            })
            .catch((e: unknown) => toast({ tone: "error", title: `Couldn't restore the artifact. ${errorMessage(e)}` }));
        },
      },
    });
    // The cursor counts from the start, so the next page needs a fresh look.
    await load(true);
  };
  useEffect(() => {
    const at = focusAt.current;
    if (at === null) return;
    focusAt.current = null;
    const buttons = listRef.current?.querySelectorAll<HTMLElement>(".lib-open");
    const target = buttons === undefined || buttons.length === 0 ? headingRef.current : buttons[Math.min(at, buttons.length - 1)];
    target?.focus();
  }, [rows]);
  // Rename closed: back to the card's menu button.
  useEffect(() => {
    if (renaming === null && renamed.current !== null) {
      menuRefs.current.get(renamed.current)?.current?.focus();
      renamed.current = null;
    }
  }, [renaming]);

  const card = (r: LibraryRow) => (
    <li key={r.id} className={view === "grid" ? "lib-card" : "lib-card lib-row"} data-testid="library-item">
      <div className="lib-thumb" aria-hidden="true">
        {r.excerpt !== null ? <p className={r.artifact_type.kind === "code" ? "lib-excerpt is-code" : "lib-excerpt"}>{r.excerpt}</p> : typeIcon(r.artifact_type)}
      </div>
      <div className="lib-body">
        <button type="button" className="lib-open" onClick={() => onOpen(r)}>
          {r.title}
        </button>
        <span className="lib-meta">
          <Badge>{typeLabel(r.artifact_type)}</Badge>
          {r.file_count > 0 && <span className="dn-help">{plural(r.file_count, "file")}</span>}
        </span>
        <span className="dn-help lib-origin">{origin(r)}</span>
        <span className="dn-help">{changed(r)}</span>
      </div>
      <DropdownMenu
        label={`More actions for “${r.title}”`}
        trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
        triggerClassName="lib-menu"
        triggerRef={menuRefFor(r.id)}
        entries={[
          { kind: "item", label: "Open", failure: "Couldn't open the artifact", run: () => onOpen(r) },
          { kind: "item", label: "Go to chat", failure: "Couldn't open the chat", run: () => onGoToChat(r) },
          { kind: "separator" },
          {
            kind: "item",
            label: "Copy",
            disabled:
              r.file_count > 0 || r.artifact_type.kind === "doc" || r.artifact_type.kind === "slides"
                ? "Use Save as… for this one"
                : undefined,
            failure: "Couldn't copy the artifact",
            run: () => copy(r),
          },
          { kind: "item", label: "Save as…", failure: "Couldn't save the artifact", run: () => save(r) },
          {
            kind: "item",
            label: "Rename",
            icon: <Pencil {...ICON} aria-hidden="true" />,
            failure: "Couldn't rename the artifact",
            run: () => {
              renamed.current = r.id;
              setRenaming(r);
            },
          },
          { kind: "separator" },
          {
            kind: "item",
            label: "Delete",
            icon: <Trash2 {...ICON} aria-hidden="true" />,
            danger: true,
            failure: "Couldn't delete the artifact",
            run: () => remove(r),
          },
        ]}
      />
    </li>
  );

  const status = useMemo(
    () => (counts.total === counts.unfiltered ? plural(counts.total, "artifact") : `${counts.total} of ${plural(counts.unfiltered, "artifact")}`),
    [counts],
  );
  const empty = state.kind === "ready" && counts.unfiltered === 0 && project === "all" && !filtered;

  return (
    <section className="settings" aria-labelledby="library-h">
      <div className="settings-column project-page library" data-testid="artifacts-page">
        <span className="dn-visually-hidden" role="status">
          {note}
        </span>
        <div className="project-head">
          <h1 id="library-h" className="project-title" ref={headingRef} tabIndex={-1}>
            Artifacts
          </h1>
        </div>

        {state.kind === "loading" && (
          <ul className="lib-grid" aria-busy="true" aria-label="Loading artifacts">
            {[0, 1, 2].map((i) => (
              <li key={i} className="lib-card">
                <Skeleton kind="block" />
                <Skeleton width="60%" />
              </li>
            ))}
          </ul>
        )}
        {state.kind === "error" && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={() => void load()}>
                Retry
              </Button>
            }
          >
            Couldn't load artifacts. {state.message}
          </InlineMessage>
        )}
        {empty && (
          <EmptyState
            title="No artifacts yet"
            action={
              <Button variant="primary" icon={<MessageSquarePlus {...ICON} aria-hidden="true" />} onClick={onNewChat}>
                New chat
              </Button>
            }
          >
            Ask for a page, a drawing or a document and it appears here.
          </EmptyState>
        )}

        {state.kind === "ready" && !empty && (
          <>
            <div className="projects-tools">
              <div className="dn-field projects-search">
                <label htmlFor={searchId}>Search artifacts</label>
                <div className="projects-search-box">
                  <Search {...ICON} aria-hidden="true" />
                  <input id={searchId} type="search" {...SEARCH_INPUT} value={query} placeholder="Title" onChange={(e) => setQuery(e.target.value)} />
                </div>
              </div>
              <div className="dn-field">
                <label htmlFor={typeId}>Type</label>
                <select id={typeId} className="dn-select" value={type} onChange={(e) => setType(e.target.value)}>
                  {TYPES.map((t) => (
                    <option key={t.value} value={t.value}>
                      {t.label}
                    </option>
                  ))}
                </select>
              </div>
              <div className="dn-field">
                <label htmlFor={projectId}>Project</label>
                <select id={projectId} className="dn-select" value={project} onChange={(e) => setProject(e.target.value)}>
                  <option value="all">All projects</option>
                  <option value="none">No project</option>
                  {projects.map((p: ProjectSummary) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              </div>
              <div className="dn-field">
                <label htmlFor={sortId}>Sort by</label>
                <select id={sortId} className="dn-select" value={sort} onChange={(e) => setSort(e.target.value as LibrarySort)}>
                  {SORTS.map((s) => (
                    <option key={s.value} value={s.value}>
                      {s.label}
                    </option>
                  ))}
                </select>
              </div>
              <div className="lib-view" role="group" aria-label="Layout">
                <IconButton size="sm" label="Grid" aria-pressed={view === "grid"} onClick={() => chooseView("grid")}>
                  <LayoutGrid {...ICON} aria-hidden="true" />
                </IconButton>
                <IconButton size="sm" label="List" aria-pressed={view === "list"} onClick={() => chooseView("list")}>
                  <List {...ICON} aria-hidden="true" />
                </IconButton>
              </div>
            </div>
            <p className="dn-help" role="status">
              {status}
            </p>

            {reloadError !== null && (
              <InlineMessage
                tone="error"
                action={
                  <Button size="sm" onClick={() => void load(true)}>
                    Retry
                  </Button>
                }
              >
                Couldn't refresh the list. {reloadError}
              </InlineMessage>
            )}
            {rows.length === 0 ? (
              <EmptyState title="No artifacts match" action={<Button onClick={clearFilters}>Clear filters</Button>}>
                Try part of a title, or another type or project.
              </EmptyState>
            ) : (
              <ul ref={listRef} className={view === "grid" ? "lib-grid" : "lib-list"} aria-label="Artifacts">
                {rows.map(card)}
              </ul>
            )}
            {next !== null && (
              <div className="lib-more">
                <Button loading={more === "loading"} disabled={more === "loading" || refreshing} onClick={() => void loadMore()}>
                  Show more
                </Button>
              </div>
            )}
          </>
        )}
      </div>

      {renaming !== null && (
        <RenameDialog
          row={renaming}
          onClose={() => setRenaming(null)}
          onRename={async (title) => {
            const done = await api.renameArtifact(renaming.conversation_id, renaming.id, title);
            onChanged(renaming.conversation_id);
            setRows((all) => all.map((x) => (x.id === done.id ? { ...x, title: done.title } : x)));
            setNote(`Renamed to ${done.title}`);
            setRenaming(null);
          }}
        />
      )}
    </section>
  );
}

function RenameDialog({ row, onClose, onRename }: { row: LibraryRow; onClose: () => void; onRename: (title: string) => Promise<void> }) {
  const [title, setTitle] = useState(row.title);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const trimmed = title.trim();
  const problem = trimmed === "" || trimmed.length > NAME_MAX ? `A name is 1–${NAME_MAX} characters.` : null;
  const submit = async () => {
    if (busy) return;
    if (problem !== null) return setError(problem);
    setBusy(true);
    try {
      await onRename(trimmed);
    } catch (e) {
      setError(`Couldn't rename it. ${errorMessage(e)}`);
      setBusy(false);
    }
  };
  return (
    <Dialog open onOpenChange={(o) => !o && !busy && onClose()} title="Rename artifact" size="medium" focusFirst={input} testId="rename-artifact">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <TextField
          ref={input}
          label="Name"
          value={title}
          error={error}
          onChange={(e) => {
            setTitle(e.target.value);
            setError(null);
          }}
        />
        <div className="dn-dialog-actions">
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" loading={busy}>
            Save name
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
