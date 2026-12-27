// Sidebar search (design: SidebarSearch, MessageSearch): one field over chats, the text of
// messages, projects and project files, in a dialog opened from the Search row or with ⌘K.
// Titles and names are matched here from the lists the app already holds and answer at once;
// message text and files are searched on this computer a moment after typing stops
// (`search_messages`) and fill their groups in place. Nothing is sent anywhere, and incognito
// chats are never listed or found.

import { FileText, Folder, MessageSquare, Search, Sparkles, User } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import type { Conversation, Id, MessageSearchResult, ProjectSummary } from "../ipc/types";
import { highlights, matches, textWords, words } from "../searchMatch";
import { Dialog } from "./Dialog";
import { ICON } from "./primitives";

/** How many results a group shows before "Show all". */
const GROUP_MAX = 5;
/** Typing this long stops for this long, then message text is searched. */
const MESSAGE_MIN_CHARS = 2;
const MESSAGE_DELAY_MS = 150;

interface Props {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  conversations: Conversation[];
  projects: ProjectSummary[];
  /** Message text and project files that match (the app's `searchMessages`). */
  searchMessages: (query: string) => Promise<MessageSearchResult>;
  onOpenChat: (id: Id) => void;
  /** Opens the chat at that message, with the words found marked. */
  onOpenMessage: (chat: Id, message: Id, query: string) => void;
  onOpenProject: (id: Id) => void;
  /** Where focus goes when it closes without opening anything: what had it before. */
  returnFocusTo: RefObject<HTMLElement | null>;
}

type Group = "recent" | "chats" | "messages" | "projects" | "files";

type Row =
  | { kind: "chat" | "project"; group: Group; id: Id; title: string; context: string }
  | {
      kind: "message";
      group: Group;
      id: Id;
      chat: Id;
      chatTitle: string;
      fromPerson: boolean;
      snippet: string;
      at: number;
    }
  | { kind: "file"; group: Group; id: Id; file: string; project: string; snippet: string }
  | { kind: "more"; group: Group; count: number };

const HEADING: Record<Group, string> = {
  recent: "Recent",
  chats: "Chats",
  messages: "Messages",
  projects: "Projects",
  files: "Files",
};
const ORDER: Group[] = ["recent", "chats", "messages", "projects", "files"];

/** What the message search has for the question typed: nothing yet, an answer, or a failure. */
type Found = { query: string; kind: "done"; result: MessageSearchResult } | { query: string; kind: "error" };

/** "Dec 3", with the year for another year. */
function shortDate(ms: number): string {
  const d = new Date(ms);
  const sameYear = d.getFullYear() === new Date().getFullYear();
  return d.toLocaleDateString(undefined, sameYear ? { day: "numeric", month: "short" } : { day: "numeric", month: "short", year: "numeric" });
}

const who = (fromPerson: boolean) => (fromPerson ? "You" : "Almend");

export function SearchDialog({
  open,
  onOpenChange,
  conversations,
  projects,
  searchMessages,
  onOpenChat,
  onOpenMessage,
  onOpenProject,
  returnFocusTo,
}: Props) {
  const [query, setQuery] = useState("");
  // The row the arrows are on, by what it is: rows arrive and leave as answers come in, and the
  // selection stays on the same one.
  const [selKey, setSelKey] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Group[]>([]);
  const [found, setFound] = useState<Found | null>(null);
  const [attempt, setAttempt] = useState(0);
  const listId = useId();
  const listRef = useRef<HTMLUListElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  // Set when a result was chosen: the view it opens takes the focus, so none is given back.
  const chosen = useRef(false);
  // The latest `searchMessages`, so a new function each render doesn't restart the search.
  const search = useRef(searchMessages);
  search.current = searchMessages;

  // Closed, it forgets what was typed: the next time it opens it starts empty.
  useEffect(() => {
    if (!open) {
      setQuery("");
      setSelKey(null);
      setExpanded([]);
      setFound(null);
    } else {
      chosen.current = false;
    }
  }, [open]);

  const q = query.trim();
  const asks = [...q].length >= MESSAGE_MIN_CHARS;

  // Message text and files, a moment after typing stops. An answer for an older question is
  // dropped, and nothing waits for it: titles are already shown.
  useEffect(() => {
    if (!open || !asks) return;
    let stale = false;
    const timer = setTimeout(() => {
      search.current(q).then(
        (result) => {
          if (!stale) setFound({ query: q, kind: "done", result });
        },
        () => {
          if (!stale) setFound({ query: q, kind: "error" });
        },
      );
    }, MESSAGE_DELAY_MS);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [open, asks, q, attempt]);

  // The answer to the question as it is now. While the next one is on its way the previous
  // answer stays, marked as old, so the list doesn't flicker or lose the selection; an older
  // failure is never shown under a new question.
  const current = asks && found?.query === q ? found : null;
  const previous = asks && current === null && found?.kind === "done" ? found : null;
  const searching = asks && current === null;
  const failed = current?.kind === "error";
  const result = current?.kind === "done" ? current.result : (previous?.result ?? null);

  const marks = textWords(query);

  const rows = useMemo<Row[]>(() => {
    const ws = words(query);
    const visible = conversations.filter((c) => !c.incognito);
    const projectName = (id: Id | null) => projects.find((x) => x.id === id)?.name ?? null;
    const chatRow = (group: Group, c: Conversation): Row => {
      const p = projectName(c.project_id);
      return { kind: "chat", group, id: c.id, title: c.title, context: p === null ? "" : `in ${p}` };
    };
    if (ws.length === 0) return visible.slice(0, GROUP_MAX).map((c) => chatRow("recent", c));
    const out: Row[] = [];
    const add = (group: Group, list: Row[]) => {
      const all = expanded.includes(group);
      out.push(...(all ? list : list.slice(0, GROUP_MAX)));
      if (!all && list.length > GROUP_MAX) out.push({ kind: "more", group, count: list.length });
    };
    add("chats", visible.filter((c) => matches(c.title, ws)).map((c) => chatRow("chats", c)));
    add(
      "messages",
      (result?.messages ?? []).map(
        (m): Row => ({
          kind: "message",
          group: "messages",
          id: m.message_id,
          chat: m.conversation_id,
          chatTitle: m.chat_title,
          fromPerson: m.from_person,
          snippet: m.snippet,
          at: m.at,
        }),
      ),
    );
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
    add(
      "files",
      (result?.files ?? []).map(
        (f): Row => ({
          kind: "file",
          group: "files",
          id: f.project_id,
          file: f.file_name,
          project: f.project,
          snippet: f.snippet,
        }),
      ),
    );
    return out;
  }, [query, conversations, projects, expanded, result]);

  const ws = words(query);
  const last = rows.length - 1;
  const keyed = selKey === null ? -1 : rows.findIndex((r) => rowKey(r) === selKey);
  const cur = keyed >= 0 ? keyed : 0;
  const select = (i: number) => {
    const row = rows[i];
    setSelKey(row === undefined ? null : rowKey(row));
  };

  useEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [cur, rows]);

  const choose = (row: Row | undefined) => {
    if (row === undefined) return;
    if (row.kind === "more") {
      setExpanded((g) => [...g, row.group]);
      return;
    }
    chosen.current = true;
    onOpenChange(false);
    if (row.kind === "chat") onOpenChat(row.id);
    else if (row.kind === "message") onOpenMessage(row.chat, row.id, q);
    else onOpenProject(row.id);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    // Enter and the arrows belong to an input method while it composes. WebKit ends the
    // composition before the Enter that confirmed a candidate: that key still reports 229.
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229 || rows.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      select(Math.min(cur + 1, last));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      select(Math.max(cur - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(rows[cur]);
    }
  };

  // The rows by group, each group named by its heading for screen readers. The Messages group
  // is there while messages are being searched or couldn't be, even with no row in it.
  const sections = ORDER.flatMap((group) => {
    const own = rows.flatMap((row, index) => (row.group === group ? [{ row, index }] : []));
    const note = group === "messages" && own.length === 0 && searching ? "searching" : null;
    return own.length > 0 || note !== null ? [{ group, rows: own, note }] : [];
  });
  const shown = rows.filter((r) => r.kind !== "more").length;
  // Every match, also those behind a "Show all" row.
  const total = sections.reduce((n, sec) => {
    const more = sec.rows.find((r) => r.row.kind === "more")?.row;
    return n + (more?.kind === "more" ? more.count : sec.rows.length);
  }, 0);
  const noResults = ws.length > 0 && rows.length === 0 && !searching && !failed;
  const count = `${total} ${total === 1 ? "result" : "results"}`;
  const status =
    ws.length === 0
      ? ""
      : noResults
        ? "No results"
        : searching
          ? "Searching messages…"
          : failed
            ? total === 0
              ? "Messages couldn't be searched"
              : `${count}, messages not searched`
            : total > shown
              ? `${shown} of ${total} results shown`
              : count;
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
            aria-label="Search chats, messages and projects"
            aria-expanded={rows.length > 0}
            aria-controls={rows.length > 0 ? listId : undefined}
            aria-activedescendant={rows.length > 0 ? `${listId}-${cur}` : undefined}
            aria-autocomplete="list"
            placeholder="Search chats, messages and projects"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelKey(null);
              setExpanded([]);
            }}
            onKeyDown={onKeyDown}
            data-testid="search-input"
          />
        </div>
        <span className="ss-status dn-help" role="status">
          {status}
        </span>
        {/* Outside the list: a button isn't something a listbox may hold. Titles keep working. */}
        {failed && (
          <div className="ss-fail" data-testid="search-failed">
            <span>Messages couldn't be searched just now.</span>
            <button
              type="button"
              className="dn-link"
              onClick={() => {
                setFound(null);
                setAttempt((n) => n + 1);
              }}
            >
              Try again
            </button>
          </div>
        )}
        {noResults ? (
          <div className="dn-empty">
            <p className="ss-empty-title">No results for “{q}”</p>
            <p>Search covers titles and names, and the text of your chats and project files.</p>
          </div>
        ) : sections.length === 0 ? (
          failed ? null : <p className="dn-help ss-none">Type to search your chats, messages and projects.</p>
        ) : (
          <ul
            className={previous === null ? "ss-list" : "ss-list is-old"}
            id={listId}
            role="listbox"
            aria-label="Results"
            aria-busy={searching}
            ref={listRef}
          >
            {sections.map((sec) => (
              <li key={sec.group} role="presentation">
                <span className="ss-group">
                  <span id={`${listId}-${sec.group}`}>{HEADING[sec.group]}</span>
                  {sec.note === "searching" && <span className="ss-group-note"> Searching…</span>}
                </span>
                <ul role="group" aria-labelledby={`${listId}-${sec.group}`} className="ss-sub">
                  {sec.rows.map(({ row, index }) => (
                    <li
                      key={rowKey(row)}
                      id={`${listId}-${index}`}
                      role="option"
                      aria-selected={index === cur}
                      aria-label={optionLabel(row)}
                      className={`${index === cur ? "ss-item is-sel" : "ss-item"}${row.kind === "message" || row.kind === "file" ? " ss-two" : ""}`}
                      onMouseMove={() => select(index)}
                      onClick={() => choose(row)}
                      data-testid="search-result"
                    >
                      {row.kind === "more" ? (
                        <span className="ss-more">
                          Show all {row.count} {row.group}
                        </span>
                      ) : row.kind === "message" || row.kind === "file" ? (
                        <>
                          {row.kind === "file" ? (
                            <FileText {...ICON} aria-hidden="true" />
                          ) : row.fromPerson ? (
                            <User {...ICON} aria-hidden="true" />
                          ) : (
                            <Sparkles {...ICON} aria-hidden="true" />
                          )}
                          <span className="ss-body">
                            <span className="ss-snip">
                              <Marked text={row.snippet} ws={marks} tag="mark" />
                            </span>
                            <span className="ss-ctx ss-sub-line">
                              {row.kind === "file"
                                ? `${row.file} · in ${row.project}`
                                : `${who(row.fromPerson)} · in ${row.chatTitle} · ${shortDate(row.at)}`}
                            </span>
                          </span>
                        </>
                      ) : (
                        <>
                          {row.kind === "chat" ? <MessageSquare {...ICON} aria-hidden="true" /> : <Folder {...ICON} aria-hidden="true" />}
                          <span className="ss-title">
                            <Marked text={row.title} ws={ws} tag="b" />
                          </span>
                          {row.context !== "" && <span className="ss-ctx">{row.context}</span>}
                        </>
                      )}
                    </li>
                  ))}
                  {sec.note === "searching" && sec.rows.length === 0 && (
                    <li role="presentation" className="ss-skel" aria-hidden="true" data-testid="search-skeleton">
                      <i className="ss-skel-icon" />
                      <span className="ss-skel-lines">
                        <i />
                        <i />
                      </span>
                    </li>
                  )}
                </ul>
              </li>
            ))}
          </ul>
        )}
        <p className="ss-foot dn-help">
          <span>↑ ↓ to move · Enter to open · Esc to close</span>
          {result !== null && <span>{result.meanings ? "Words and close meanings" : "Words"}</span>}
        </p>
      </div>
    </Dialog>
  );
}

function rowKey(row: Row): string {
  switch (row.kind) {
    case "more":
      return `more-${row.group}`;
    case "file":
      return `file-${row.id}-${row.file}`;
    default:
      return `${row.kind}-${row.id}`;
  }
}

/** What a screen reader says for a message or file; the rest read their text. */
function optionLabel(row: Row): string | undefined {
  if (row.kind === "message") {
    return `Message from ${who(row.fromPerson)} in ${row.chatTitle}, ${shortDate(row.at)}: ${row.snippet}`;
  }
  if (row.kind === "file") return `File ${row.file} in ${row.project}: ${row.snippet}`;
  return undefined;
}

/** Text with the typed words in bold (titles) or marked (snippets). */
function Marked({ text, ws, tag }: { text: string; ws: string[]; tag: "b" | "mark" }) {
  const Tag = tag;
  const parts: React.ReactNode[] = [];
  let at = 0;
  for (const [a, b] of highlights(text, ws)) {
    if (a > at) parts.push(text.slice(at, a));
    parts.push(<Tag key={a}>{text.slice(a, b)}</Tag>);
    at = b;
  }
  parts.push(text.slice(at));
  return <>{parts}</>;
}
