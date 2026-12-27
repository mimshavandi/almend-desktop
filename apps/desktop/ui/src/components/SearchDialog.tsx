// Sidebar search (design: SidebarSearch): one field over chats and projects, in a dialog opened
// from the Search row or with ⌘K. Titles and names only, matched here from the lists the app
// already holds: nothing is sent anywhere, and incognito chats are never listed.

import { Folder, MessageSquare, Search } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import type { Conversation, Id, ProjectSummary } from "../ipc/types";
import { highlights, matches, words } from "../searchMatch";
import { Dialog } from "./Dialog";
import { ICON } from "./primitives";

/** How many results a group shows before "Show all". */
const GROUP_MAX = 5;

interface Props {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  conversations: Conversation[];
  projects: ProjectSummary[];
  onOpenChat: (id: Id) => void;
  onOpenProject: (id: Id) => void;
  /** Where focus goes when it closes without opening anything: what had it before. */
  returnFocusTo: RefObject<HTMLElement | null>;
}

type Group = "recent" | "chats" | "projects";

type Row =
  | { kind: "chat" | "project"; group: Group; id: Id; title: string; context: string }
  | { kind: "more"; group: Group; count: number };

const HEADING: Record<Group, string> = { recent: "Recent", chats: "Chats", projects: "Projects" };

export function SearchDialog({ open, onOpenChange, conversations, projects, onOpenChat, onOpenProject, returnFocusTo }: Props) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const [expanded, setExpanded] = useState<Group[]>([]);
  const listId = useId();
  const listRef = useRef<HTMLUListElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  // Set when a result was chosen: the view it opens takes the focus, so none is given back.
  const chosen = useRef(false);

  // Closed, it forgets what was typed: the next time it opens it starts empty.
  useEffect(() => {
    if (!open) {
      setQuery("");
      setSelected(0);
      setExpanded([]);
    } else {
      chosen.current = false;
    }
  }, [open]);

  const rows = useMemo<Row[]>(() => {
    const visible = conversations.filter((c) => !c.incognito);
    const projectName = (id: Id | null) => projects.find((x) => x.id === id)?.name ?? null;
    const chatRow = (group: Group, c: Conversation): Row => {
      const p = projectName(c.project_id);
      return { kind: "chat", group, id: c.id, title: c.title, context: p === null ? "" : `in ${p}` };
    };
    const ws = words(query);
    if (ws.length === 0) return visible.slice(0, GROUP_MAX).map((c) => chatRow("recent", c));
    const out: Row[] = [];
    const add = (group: Group, found: Row[]) => {
      const all = expanded.includes(group);
      out.push(...(all ? found : found.slice(0, GROUP_MAX)));
      if (!all && found.length > GROUP_MAX) out.push({ kind: "more", group, count: found.length });
    };
    add("chats", visible.filter((c) => matches(c.title, ws)).map((c) => chatRow("chats", c)));
    add(
      "projects",
      projects
        .filter((x) => matches(x.name, ws))
        .map((x): Row => ({
          kind: "project",
          group: "projects",
          id: x.id,
          title: x.name,
          context: `${x.chats} ${x.chats === 1 ? "chat" : "chats"}`,
        })),
    );
    return out;
  }, [query, conversations, projects, expanded]);

  const ws = words(query);
  const last = rows.length - 1;
  const current = Math.min(selected, Math.max(last, 0));

  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [current, rows]);

  const choose = (row: Row | undefined) => {
    if (row === undefined) return;
    if (row.kind === "more") {
      setExpanded((g) => [...g, row.group]);
      return;
    }
    chosen.current = true;
    onOpenChange(false);
    if (row.kind === "chat") onOpenChat(row.id);
    else onOpenProject(row.id);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    // Enter and the arrows belong to an input method while it composes. WebKit ends the
    // composition before the Enter that confirmed a candidate: that key still reports 229.
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229 || rows.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelected(Math.min(current + 1, last));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelected(Math.max(current - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(rows[current]);
    }
  };

  // The rows by group, each group named by its heading for screen readers.
  const sections: { group: Group; rows: { row: Row; index: number }[] }[] = [];
  rows.forEach((row, index) => {
    const last = sections.at(-1);
    if (last?.group === row.group) last.rows.push({ row, index });
    else sections.push({ group: row.group, rows: [{ row, index }] });
  });
  const found = rows.filter((r) => r.kind !== "more").length;
  // Every match, also those behind a "Show all" row.
  const total = sections.reduce((n, sec) => {
    const more = sec.rows.find((r) => r.row.kind === "more")?.row;
    return n + (more?.kind === "more" ? more.count : sec.rows.length);
  }, 0);
  const noResults = ws.length > 0 && rows.length === 0;
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="Search"
      size="medium"
      focusFirst={inputRef}
      returnFocusTo={returnFocusTo}
      leaveFocus={chosen}
      testId="search-dialog"
    >
      <div className="ss">
        <div className="ss-box">
          <Search {...ICON} aria-hidden="true" />
          <input
            ref={inputRef}
            type="search"
            role="combobox"
            aria-label="Search chats and projects"
            aria-expanded={rows.length > 0}
            aria-controls={rows.length > 0 ? listId : undefined}
            aria-activedescendant={rows.length > 0 ? `${listId}-${current}` : undefined}
            aria-autocomplete="list"
            placeholder="Search chats and projects"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelected(0);
              setExpanded([]);
            }}
            onKeyDown={onKeyDown}
            data-testid="search-input"
          />
        </div>
        <span className="dn-visually-hidden" role="status">
          {ws.length === 0
            ? ""
            : noResults
              ? "No results"
              : total > found
                ? `${found} of ${total} results shown`
                : `${total} ${total === 1 ? "result" : "results"}`}
        </span>
        {noResults ? (
          <div className="dn-empty">
            <p className="ss-empty-title">No results for “{query.trim()}”</p>
            <p>Search covers titles and names, not message text.</p>
          </div>
        ) : rows.length === 0 ? (
          <p className="dn-help ss-none">Type to search your chats and projects.</p>
        ) : (
          <ul className="ss-list" id={listId} role="listbox" aria-label="Results" ref={listRef}>
            {sections.map((sec) => (
              <li key={sec.group} role="presentation">
                <span className="ss-group" id={`${listId}-${sec.group}`}>
                  {HEADING[sec.group]}
                </span>
                <ul role="group" aria-labelledby={`${listId}-${sec.group}`} className="ss-sub">
                  {sec.rows.map(({ row, index }) => (
                    <li
                      key={row.kind === "more" ? `more-${row.group}` : `${row.kind}-${row.id}`}
                      id={`${listId}-${index}`}
                      role="option"
                      aria-selected={index === current}
                      className={index === current ? "ss-item is-sel" : "ss-item"}
                      onMouseMove={() => setSelected(index)}
                      onClick={() => choose(row)}
                      data-testid="search-result"
                    >
                      {row.kind === "more" ? (
                        <span className="ss-more">
                          Show all {row.count} {row.group}
                        </span>
                      ) : (
                        <>
                          {row.kind === "chat" ? <MessageSquare {...ICON} aria-hidden="true" /> : <Folder {...ICON} aria-hidden="true" />}
                          <span className="ss-title">
                            <Marked title={row.title} ws={ws} />
                          </span>
                          {row.context !== "" && <span className="ss-ctx">{row.context}</span>}
                        </>
                      )}
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        )}
        <p className="ss-foot dn-help">↑ ↓ to move · Enter to open · Esc to close</p>
      </div>
    </Dialog>
  );
}

/** A title with the typed words in bold. */
function Marked({ title, ws }: { title: string; ws: string[] }) {
  const parts: React.ReactNode[] = [];
  let at = 0;
  for (const [a, b] of highlights(title, ws)) {
    if (a > at) parts.push(title.slice(at, a));
    parts.push(<b key={a}>{title.slice(a, b)}</b>);
    at = b;
  }
  parts.push(title.slice(at));
  return <>{parts}</>;
}
