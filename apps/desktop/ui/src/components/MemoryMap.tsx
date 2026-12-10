import { MoreHorizontal, Plus, Search, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type AliasKind,
  type EntityKind,
  type EntityLink,
  type EntityPanelView,
  type EntityRow,
  type MemoryOverview,
  type MergeProposalView,
  type WaitingMap,
} from "../ipc/types";
import { Dialog } from "./Dialog";
import { DropdownMenu } from "./DropdownMenu";
import { Badge, Button, EmptyState, ICON, IconButton, InlineMessage, Select, Skeleton, TextField } from "./primitives";
import { useToast } from "./toast";

/**
 * The People, Organisations and Projects tabs of Settings › Memory, the entity panel, and the
 * link and merge rows of Waiting for you (MemoryMap in the Design System, approved 2026-12-01).
 * Lists only: no graph. Every name, alias and source is shown as plain text, and a link from
 * someone else's content is shown as their claim.
 */

const UNDO_MS = 10_000;

export const KIND_WORDS: Record<EntityKind, { one: string; many: string; add: string; manyLower: string }> = {
  person: { one: "Person", many: "People", add: "Add person", manyLower: "people" },
  organisation: { one: "Organisation", many: "Organisations", add: "Add organisation", manyLower: "organisations" },
  project: { one: "Project", many: "Projects", add: "Add project", manyLower: "projects" },
};

const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short" });
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** The help line under a row's name. */
export function rowHelp(e: EntityRow): string {
  const owe = e.commitments.map((c) => (c.you_owe ? "You owe" : "Owes you") + (c.due_at === null ? "" : ` by ${day(c.due_at)}`));
  const parts: string[] =
    e.kind === "person"
      ? [...e.works_at, ...e.projects, ...owe]
      : e.kind === "organisation"
        ? [...e.domains, ...(e.people > 0 ? [plural(e.people, "person", "people")] : []), ...e.projects]
        : [
            ...(e.people > 0 ? [plural(e.people, "person", "people")] : []),
            ...(e.organisations > 0 ? [plural(e.organisations, "organisation", "organisations")] : []),
            ...(e.commitments.length > 0 ? [plural(e.commitments.length, "commitment", "commitments")] : []),
            ...(e.threads > 0 ? [plural(e.threads, "thread", "threads")] : []),
          ];
  return parts.length === 0 ? e.scope_label : parts.join(" · ");
}

/** A link in words, from the point of view of the entity being viewed (or the list's own). */
export function linkWords(l: EntityLink, viewing: string | null): string {
  const other = l.other_name ?? "";
  switch (l.kind) {
    case "works_at":
      return viewing === l.entity_id ? `Works at ${other}` : viewing === l.other_id ? `${l.entity_name} works here` : `${l.entity_name} works at ${other}`;
    case "member_of":
      return viewing === l.entity_id ? `Member of ${other}` : viewing === l.other_id ? `${l.entity_name} is a member` : `${l.entity_name} is a member of ${other}`;
    case "about":
      return `Thread: ${l.target ?? ""}`;
    case "owes_user":
      return `${l.entity_name} owes you`;
    case "owed_by_user":
      return `You owe ${l.entity_name}`;
  }
}

/** Where a link came from, in words. */
export function linkSource(l: EntityLink): string {
  const d = day(l.updated_at);
  if (l.created_by === "headers") return `From your mail headers, ${d}`;
  if (l.created_by === "user") return l.trust === "user_confirmed" ? `You confirmed this, ${d}` : `You added this, ${d}`;
  return l.source === undefined ? "Suggested by Almend" : `Read in “${l.source.title}”, ${day(l.source.at)}`;
}

function aliasSource(created_by: string, at: number): string {
  if (created_by === "headers") return "From your mail";
  if (created_by === "user") return "You added this";
  return `Suggested by Almend, ${day(at)}`;
}

// ---- a tab

export function MapTab({
  api,
  kind,
  overview,
  version,
  onChanged,
  onOpenMemories,
}: {
  api: Api;
  kind: EntityKind;
  overview: MemoryOverview | null;
  /** Changes when something outside this tab changed the map. */
  version: number;
  /** Called after this tab changed the map. */
  onChanged: () => void;
  /** Shows the Memories tab for one subject. */
  onOpenMemories: (subject: string) => void;
}) {
  const toast = useToast();
  const words = KIND_WORDS[kind];
  const [rows, setRows] = useState<EntityRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [mergeFrom, setMergeFrom] = useState<EntityRow | null>(null);
  const [total, setTotal] = useState(0);
  const opener = useRef<HTMLElement | null>(null);
  const id = useId();

  const load = useCallback(async () => {
    setError(null);
    try {
      const q = { kind, ...(query === "" ? {} : { query }), ...(scope === "" ? {} : { scope }) };
      const [shown, all] = await Promise.all([api.listMemoryEntities(q), api.listMemoryEntities({ kind })]);
      setRows(shown);
      setTotal(all.length);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, [api, kind, query, scope]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: reload when the map changed elsewhere
  useEffect(() => {
    void load();
  }, [load, version]);

  const changed = async () => {
    onChanged();
    await load();
  };
  const failed = (what: string) => (e: unknown) => toast({ tone: "error", title: `${what} ${errorMessage(e)}` });

  const remove = (e: EntityRow) =>
    api
      .deleteMemoryEntity(e.id)
      .then((u) => {
        setOpen(null);
        toast({
          tone: "info",
          title: `${e.name} and ${plural(u.count, "link", "links")} deleted`,
          duration: UNDO_MS,
          action: {
            label: "Undo",
            onAction: () => void api.restoreMemoryEntity(u.undo).then(changed).catch(failed("Couldn't undo.")),
          },
        });
        return changed();
      })
      .catch(failed("Couldn't delete it."));

  const filtering = query !== "" || scope !== "";

  return (
    <section className="card" aria-labelledby={`${id}-h`}>
      <div className="card-head">
        <h2 id={`${id}-h`}>{words.many}</h2>
        <Button size="sm" variant="secondary" icon={<Plus {...ICON} aria-hidden="true" />} onClick={() => setAdding(true)}>
          {words.add}
        </Button>
      </div>
      <div className="memory-toolbar">
        <div className="memory-search">
          <Search {...ICON} aria-hidden="true" />
          <TextField
            label={`Search ${words.manyLower}`}
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setQuery("");
            }}
          />
        </div>
        <div className="dn-field">
          <label htmlFor={`${id}-where`}>Where</label>
          <Select
            id={`${id}-where`}
            value={scope}
            groups={[{ label: "Where", options: (overview?.scopes ?? []).map((s) => ({ value: s.scope, label: s.scope === "account" ? "Account" : s.label })) }]}
            placeholder="Everywhere"
            emptyText="No places"
            onValueChange={setScope}
          />
        </div>
      </div>
      <p className="dn-help" role="status" aria-live="polite">
        {rows === null ? "" : filtering ? `${rows.length} of ${total} match` : plural(total, words.one.toLowerCase(), words.manyLower)}
      </p>

      {adding && (
        <AddEntityForm
          api={api}
          kind={kind}
          scopes={overview?.scopes ?? []}
          onCancel={() => setAdding(false)}
          onAdded={async () => {
            setAdding(false);
            await changed();
          }}
        />
      )}

      {rows === null && error === null ? (
        <div aria-busy="true">
          {[0, 1, 2].map((i) => (
            <div className="row" key={i}>
              <Skeleton width="60%" />
            </div>
          ))}
        </div>
      ) : error !== null ? (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" variant="secondary" onClick={() => void load()}>
              Retry
            </Button>
          }
        >
          Couldn't load the {words.manyLower} in memory. {error}
        </InlineMessage>
      ) : rows !== null && rows.length === 0 && !adding ? (
        filtering ? (
          <EmptyState
            title={`No ${words.manyLower} match these filters.`}
            action={
              <Button
                variant="ghost"
                onClick={() => {
                  setQuery("");
                  setScope("");
                }}
              >
                Clear filters
              </Button>
            }
          >
            Try other words, or clear the filters.
          </EmptyState>
        ) : (
          <EmptyState
            title={`No ${words.manyLower} yet`}
            action={
              <Button variant="secondary" onClick={() => setAdding(true)}>
                {words.add}
              </Button>
            }
          >
            {words.many} appear here from your mail and chats, or when you add one.
          </EmptyState>
        )
      ) : (
        rows?.map((e) => (
          <div className="row" key={e.id} data-testid="memory-entity-row">
            <button
              type="button"
              className="memory-open"
              aria-label={`Open ${e.name}. ${rowHelp(e)}`}
              onClick={(ev) => {
                opener.current = ev.currentTarget;
                setOpen(e.id);
              }}
            >
              <span className="row-title">{e.name}</span>
              <span className="dn-help">{rowHelp(e)}</span>
            </button>
            <div className="row-actions">
              {e.waiting > 0 && <Badge tone="neutral">{e.waiting} waiting</Badge>}
              {!e.is_self && (
                <DropdownMenu
                  label={`More for ${e.name}`}
                  trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
                  entries={[
                    { kind: "item", label: "Merge with…", failure: "Couldn't merge", run: () => setMergeFrom(e) },
                    {
                      kind: "item",
                      label: "Delete",
                      danger: true,
                      icon: <Trash2 {...ICON} aria-hidden="true" />,
                      failure: "Couldn't delete",
                      run: () => remove(e),
                    },
                  ]}
                />
              )}
            </div>
          </div>
        ))
      )}

      {open !== null && (
        <EntityPanel
          api={api}
          id={open}
          version={version}
          onClose={() => {
            setOpen(null);
            requestAnimationFrame(() => opener.current?.focus());
          }}
          onChanged={changed}
          onDelete={remove}
          onMerge={setMergeFrom}
          onOpenMemories={onOpenMemories}
        />
      )}

      {mergeFrom !== null && (
        <MergeDialog
          api={api}
          from={mergeFrom}
          onClose={() => setMergeFrom(null)}
          onMerged={async (into, undo) => {
            const from = mergeFrom;
            setMergeFrom(null);
            setOpen(null);
            toast({
              tone: "info",
              title: `${from.name} merged into ${into.name}`,
              duration: UNDO_MS,
              action: {
                label: "Undo",
                onAction: () => void api.undoMemoryMerge(undo).then(changed).catch(failed("Couldn't undo.")),
              },
            });
            await changed();
          }}
        />
      )}
    </section>
  );
}

function AddEntityForm({
  api,
  kind,
  scopes,
  onCancel,
  onAdded,
}: {
  api: Api;
  kind: EntityKind;
  scopes: MemoryOverview["scopes"];
  onCancel: () => void;
  onAdded: () => Promise<void>;
}) {
  const id = useId();
  const [name, setName] = useState("");
  const [scope, setScope] = useState("account");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => box.current?.focus(), []);
  return (
    <form
      className="row row-form memory-form"
      aria-label={KIND_WORDS[kind].add}
      onSubmit={(e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        api
          .addMemoryEntity(kind, name, scope)
          .then(onAdded)
          .catch((err: unknown) => {
            setError(`Couldn't add it. ${errorMessage(err)}`);
            setBusy(false);
          });
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") onCancel();
      }}
    >
      <div className="memory-form-row">
        <TextField ref={box} label="Name" value={name} onChange={(e) => setName(e.target.value)} />
        <div className="dn-field">
          <label htmlFor={`${id}-scope`}>Applies to</label>
          <Select
            id={`${id}-scope`}
            value={scope}
            groups={[{ label: "Applies to", options: scopes.map((s) => ({ value: s.scope, label: s.label })) }]}
            placeholder="Everywhere"
            emptyText="No places"
            onValueChange={(v) => v !== "" && setScope(v)}
          />
        </div>
      </div>
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      <div className="row-actions">
        <Button type="submit" size="sm" variant="primary" loading={busy} disabled={name.trim() === ""}>
          Add
        </Button>
        <Button size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

// ---- the panel

function EntityPanel({
  api,
  id,
  version,
  onClose,
  onChanged,
  onDelete,
  onMerge,
  onOpenMemories,
}: {
  api: Api;
  id: string;
  version: number;
  onClose: () => void;
  onChanged: () => Promise<void>;
  onDelete: (e: EntityRow) => Promise<void>;
  onMerge: (e: EntityRow) => void;
  onOpenMemories: (subject: string) => void;
}) {
  const toast = useToast();
  const [panel, setPanel] = useState<EntityPanelView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);

  const load = useCallback(async () => {
    try {
      setPanel(await api.memoryEntity(id));
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, [api, id]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: reload when the map changed elsewhere
  useEffect(() => {
    void load();
  }, [load, version]);
  useEffect(() => title.current?.focus(), []);

  const failed = (what: string) => (e: unknown) => toast({ tone: "error", title: `${what} ${errorMessage(e)}` });
  const r = panel?.row;
  const links = (panel?.links ?? []).filter((l) => l.kind !== "owes_user" && l.kind !== "owed_by_user");
  const group = (title: string, items: EntityLink[]) =>
    items.length === 0 ? null : (
      <section aria-label={title}>
        <h3>{title}</h3>
        <ul className="memory-sources">
          {items.map((l) => (
            <li key={l.id}>
              <div>
                <span>{linkWords(l, id)}</span>
                {l.status === "pending" && <Badge tone="neutral">Waiting</Badge>}
                {l.third_party && <Badge tone="warning">From someone else</Badge>}
                <p className="dn-help">{linkSource(l)}</p>
                {l.created_by === "headers" && <p className="dn-help">It won't come back from the same mail. New mail can suggest it again, and you decide then.</p>}
              </div>
              <Button
                size="sm"
                variant="ghost"
                aria-label={`Remove “${linkWords(l, id)}”`}
                onClick={() => void api.removeMemoryLink(l.id).then(async () => { await load(); await onChanged(); }).catch(failed("Couldn't remove it."))}
              >
                Remove
              </Button>
            </li>
          ))}
        </ul>
      </section>
    );

  return (
    <aside
      className="memory-why"
      role="dialog"
      aria-modal="false"
      aria-labelledby="memory-entity-h"
      onKeyDown={(e) => {
        if (e.key === "Escape") onClose();
      }}
    >
      <div className="card-head">
        <div>
          <h2 id="memory-entity-h" ref={title} tabIndex={-1}>
            {r?.name ?? "Loading…"}
          </h2>
          {r !== undefined && <p className="dn-help">{KIND_WORDS[r.kind].one}</p>}
        </div>
        <IconButton label="Close" onClick={onClose}>
          <X {...ICON} aria-hidden="true" />
        </IconButton>
      </div>
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      {panel === null && error === null && <Skeleton kind="block" />}
      {panel !== null && r !== undefined && (
        <>
          <section aria-labelledby="memory-entity-aka">
            <h3 id="memory-entity-aka">Also known as</h3>
            {panel.aliases.length === 0 && <p className="dn-help">Nothing else yet.</p>}
            <ul className="memory-sources">
              {panel.aliases.map((a) => (
                <li key={a.id}>
                  <div>
                    <span>{a.value}</span>
                    <p className="dn-help">{aliasSource(a.created_by, a.at)}</p>
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label={`Remove alias “${a.value}” from ${r.name}`}
                    onClick={() => void api.removeMemoryAlias(r.id, a.id).then(setPanel).catch(failed("Couldn't remove it."))}
                  >
                    Remove
                  </Button>
                </li>
              ))}
            </ul>
            {adding ? (
              <AliasForm
                entityKind={r.kind}
                onCancel={() => setAdding(false)}
                onAdd={async (kind, value) => {
                  setPanel(await api.addMemoryAlias(r.id, kind, value));
                  setAdding(false);
                  await onChanged();
                }}
              />
            ) : (
              <Button size="sm" variant="ghost" onClick={() => setAdding(true)}>
                Add alias
              </Button>
            )}
          </section>
          {group("Works at", links.filter((l) => l.kind === "works_at"))}
          {group("Member of", links.filter((l) => l.kind === "member_of"))}
          {group("Threads about", links.filter((l) => l.kind === "about"))}
          {r.commitments.length > 0 && (
            <section aria-label="Open with them">
              <h3>Open with them</h3>
              <ul className="memory-sources">
                {r.commitments.map((c) => (
                  <li key={c.link_id}>
                    <span>
                      {c.you_owe ? `You owe ${r.name}` : `${r.name} owes you`}
                      {c.text === "" ? "" : `: ${c.text}`} · {c.due_at === null ? "no date" : `due ${day(c.due_at)}`}
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          )}
          <section aria-label="Memories about them">
            <h3>Memories about them</h3>
            <Button size="sm" variant="ghost" disabled={panel.memories === 0} onClick={() => onOpenMemories(r.name)}>
              {plural(panel.memories, "memory", "memories")}
            </Button>
          </section>
          {!r.is_self && (
            <div className="row-actions">
              <Button size="sm" variant="secondary" onClick={() => onMerge(r)}>
                Merge with…
              </Button>
              <Button size="sm" variant="ghost" onClick={() => void onDelete(r)}>
                Delete
              </Button>
            </div>
          )}
        </>
      )}
    </aside>
  );
}

function AliasForm({
  entityKind,
  onAdd,
  onCancel,
}: {
  entityKind: EntityKind;
  onAdd: (kind: AliasKind, value: string) => Promise<void>;
  onCancel: () => void;
}) {
  const id = useId();
  const [kind, setKind] = useState<AliasKind>("name");
  const [value, setValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => box.current?.focus(), []);
  return (
    <form
      className="memory-form"
      aria-label="Add alias"
      onSubmit={(e) => {
        e.preventDefault();
        setError(null);
        onAdd(kind, value).catch((err: unknown) => setError(errorMessage(err)));
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      <div className="dn-field">
        <label htmlFor={`${id}-kind`}>Kind</label>
        <Select
          id={`${id}-kind`}
          value={kind}
          groups={[
            {
              label: "Kind",
              options: [
                { value: "name", label: "Name" },
                { value: "email", label: "Email address" },
                // A domain names an organisation, never a person or a project.
                ...(entityKind === "organisation" ? [{ value: "domain", label: "Domain" }] : []),
              ],
            },
          ]}
          placeholder="Kind"
          emptyText="None"
          onValueChange={(v) => v !== "" && setKind(v as AliasKind)}
        />
      </div>
      <TextField ref={box} label="Alias" value={value} error={error} onChange={(e) => setValue(e.target.value)} />
      <div className="row-actions">
        <Button type="submit" size="sm" variant="primary" disabled={value.trim() === ""}>
          Add
        </Button>
        <Button size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

// ---- merge

function MergeDialog({
  api,
  from,
  onClose,
  onMerged,
}: {
  api: Api;
  from: EntityRow;
  onClose: () => void;
  onMerged: (into: EntityRow, undo: string) => Promise<void>;
}) {
  const [query, setQuery] = useState("");
  const [options, setOptions] = useState<EntityRow[]>([]);
  const [into, setInto] = useState<EntityRow | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    api
      .listMemoryEntities({ kind: from.kind, scope: from.scope, ...(query === "" ? {} : { query }) })
      .then((r) => alive && setOptions(r.filter((o) => o.id !== from.id && !o.is_self)))
      .catch((e: unknown) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api, from, query]);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Merge ${from.name} with…`} size="medium">
      <div className="memory-form">
        <TextField label={`Search ${KIND_WORDS[from.kind].manyLower}`} type="search" value={query} onChange={(e) => setQuery(e.target.value)} />
        <ul className="memory-sources" aria-label="Choose where it goes">
          {options.map((o) => (
            <li key={o.id}>
              <Button size="sm" variant={into?.id === o.id ? "primary" : "ghost"} aria-pressed={into?.id === o.id} onClick={() => setInto(o)}>
                {o.name}
              </Button>
              <span className="dn-help">{rowHelp(o)}</span>
            </li>
          ))}
          {options.length === 0 && <li className="dn-help">No other {KIND_WORDS[from.kind].manyLower} to merge with.</li>}
        </ul>
        {into !== null && (
          <p>
            {from.name} goes into {into.name}: its aliases, links and memories move there.
          </p>
        )}
        {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
        <div className="row-actions">
          <Button
            variant="primary"
            size="sm"
            disabled={into === null}
            loading={busy}
            onClick={() => {
              if (into === null) return;
              setBusy(true);
              api
                .mergeMemoryEntities(from.id, into.id)
                .then((u) => onMerged(into, u.undo))
                .catch((e: unknown) => {
                  setError(`Couldn't merge. ${errorMessage(e)}`);
                  setBusy(false);
                });
            }}
          >
            Merge
          </Button>
          <Button size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

// ---- in Waiting for you

export function WaitingMapRows({ api, waiting, onChanged }: { api: Api; waiting: WaitingMap; onChanged: () => Promise<void> }) {
  const toast = useToast();
  const failed = (what: string) => (e: unknown) => toast({ tone: "error", title: `${what} ${errorMessage(e)}` });
  const done = (title: string, undo?: { label: string; run: () => Promise<unknown> }) => async () => {
    toast({
      tone: "info",
      title,
      ...(undo === undefined
        ? {}
        : {
            duration: UNDO_MS,
            action: { label: undo.label, onAction: () => void undo.run().then(onChanged).catch(failed("Couldn't undo.")) },
          }),
    });
    await onChanged();
  };
  return (
    <>
      {waiting.links.map((l) => {
        const words = linkWords(l, null);
        const claim = l.third_party ? `${l.source === undefined ? "Someone else's content" : `“${l.source.title}”`} says: ${words}.` : `${words}.`;
        return (
          <div className="row" key={l.id} data-testid="memory-waiting-link">
            <div className="row-main">
              <span className="row-title memory-text">{claim}</span>
              <span className="dn-help">
                Link · {l.source === undefined ? "Suggested by Almend" : `Read in “${l.source.title}”, ${day(l.source.at)}`}
              </span>
              {l.third_party && (
                <span className="dn-help">
                  <Badge tone="warning">From someone else</Badge> It can only describe what they said.
                </span>
              )}
            </div>
            <div className="row-actions">
              <Button size="sm" variant="secondary" aria-label={`Keep: ${words}`} onClick={() => void api.keepMemoryLink(l.id).then(done("Link kept")).catch(failed("Couldn't keep it."))}>
                Keep
              </Button>
              <Button size="sm" variant="ghost" aria-label={`Dismiss: ${words}`} onClick={() => void api.dismissMemoryLink(l.id).then(done("Suggestion dismissed")).catch(failed("Couldn't dismiss it."))}>
                Dismiss
              </Button>
            </div>
          </div>
        );
      })}
      {waiting.merges.map((m) => (
        <MergeRow key={m.id} api={api} m={m} done={done} failed={failed} />
      ))}
    </>
  );
}

function MergeRow({
  api,
  m,
  done,
  failed,
}: {
  api: Api;
  m: MergeProposalView;
  done: (title: string, undo?: { label: string; run: () => Promise<unknown> }) => () => Promise<void>;
  failed: (what: string) => (e: unknown) => void;
}) {
  return (
    <div className="row" data-testid="memory-waiting-merge">
      <div className="row-main">
        <span className="row-title">
          {m.from.name} and {m.into.name} might be one {KIND_WORDS[m.into.kind].one.toLowerCase()}.
        </span>
        <span className="dn-help">Same name. They're only merged if you say so.</span>
      </div>
      <div className="row-actions">
        <Button
          size="sm"
          variant="secondary"
          aria-label={`Merge ${m.from.name} into ${m.into.name}`}
          onClick={() =>
            void api
              .mergeMemoryEntities(m.from.id, m.into.id)
              .then((u) => done(`${m.from.name} merged into ${m.into.name}`, { label: "Undo", run: () => api.undoMemoryMerge(u.undo) })())
              .catch(failed("Couldn't merge."))
          }
        >
          Merge
        </Button>
        <Button size="sm" variant="ghost" onClick={() => void api.keepEntitiesSeparate(m.id).then(done("Kept separate")).catch(failed("Couldn't answer."))}>
          Keep separate
        </Button>
        <Button size="sm" variant="ghost" aria-label={`Dismiss: ${m.from.name} and ${m.into.name}`} onClick={() => void api.dismissMemoryMerge(m.id).then(done("Suggestion dismissed")).catch(failed("Couldn't dismiss it."))}>
          Dismiss
        </Button>
      </div>
    </div>
  );
}
