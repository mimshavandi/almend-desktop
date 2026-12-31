import { BookmarkCheck, FileText, MessageSquare, MoreHorizontal, Pencil, Plus, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type MemoryFilter,
  type MemoryInput,
  type MemoryItem,
  type MemoryKind,
  type MemoryOverview,
  type MemorySource,
  type MemoryWhy,
  type WaitingMap,
} from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { DropdownMenu } from "./DropdownMenu";
import { MapTab, WaitingMapRows } from "./MemoryMap";
import { Badge, Button, EmptyState, ICON, IconButton, InlineMessage, SearchField, Select, Skeleton, Switch, Tabs, tabPanelProps, TextField } from "./primitives";
import { useToast } from "./toast";

/**
 * Settings › Memory (MemorySettings in the Design System): the switches,
 * **Waiting for you**, and the list with Why, Export and Delete all. Everything a memory says
 * is shown as plain text, and a memory from someone else's content is shown as their claim.
 */

const UNDO_MS = 10_000;

const KINDS: { value: MemoryKind; label: string }[] = [
  { value: "preference", label: "Preference" },
  { value: "fact", label: "Fact" },
  { value: "person", label: "Person" },
  { value: "commitment", label: "Commitment" },
  { value: "project", label: "Project" },
  { value: "style", label: "Style" },
  { value: "correction", label: "Correction" },
];
const KIND_LABEL = Object.fromEntries(KINDS.map((k) => [k.value, k.label])) as Record<MemoryKind, string>;

function day(ms: number): string {
  return new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** "2 h ago" for today's, else the date. */
function when(ms: number, now = Date.now()): string {
  const min = Math.round((now - ms) / 60_000);
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  if (min < 24 * 60) return `${Math.round(min / 60)} h ago`;
  return day(ms);
}

/** The first six words, for a control's name. */
export function short(text: string): string {
  const w = text.trim().split(/\s+/);
  return w.length > 6 ? `${w.slice(0, 6).join(" ")}…` : w.join(" ");
}

const fromWhat = (s: MemorySource | undefined): string =>
  s === undefined ? "" : s.kind === "file" ? " from a file" : s.kind === "message" ? " from a chat" : "";

/** "Preference · About you · Everywhere · You said this, 3 Nov". */
function helpLine(m: MemoryItem): string {
  const who = m.said_by_you
    ? `You said this, ${day(m.updated_at)}`
    : m.kept_by_you
      ? `Kept by you${fromWhat(m.source)}, ${day(m.updated_at)}`
      : `Remembered${fromWhat(m.source)}, ${day(m.updated_at)}`;
  return [KIND_LABEL[m.kind], m.subject, m.scope_label, who].join(" · ");
}

type Form = { kind: "new" } | { kind: "edit"; id: string };
type Tab = "memories" | "person" | "organisation" | "project";
const TABS: { id: Tab; label: string }[] = [
  { id: "memories", label: "Memories" },
  { id: "person", label: "People" },
  { id: "organisation", label: "Organisations" },
  { id: "project", label: "Projects" },
];

export function MemoryPage({ api, onOpenSource }: { api: Api; onOpenSource?: ((chat: string, message: string, quote: string) => void) | undefined }) {
  const toast = useToast();
  const [overview, setOverview] = useState<MemoryOverview | null>(null);
  const [pending, setPending] = useState<MemoryItem[]>([]);
  const [all, setAll] = useState<MemoryItem[] | null>(null);
  const [shown, setShown] = useState<{ items: MemoryItem[]; total: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<MemoryFilter>({});
  const [form, setForm] = useState<Form | null>(null);
  const [whyId, setWhyId] = useState<string | null>(null);
  const [confirmAll, setConfirmAll] = useState(false);
  const [announce, setAnnounce] = useState("");
  const [tab, setTab] = useState<Tab>("memories");
  const [waitingMap, setWaitingMap] = useState<WaitingMap>({ links: [], merges: [] });
  // Bumped when the map changed, so the open tab and panel load again.
  const [mapVersion, setMapVersion] = useState(0);
  const listHead = useRef<HTMLHeadingElement>(null);
  const waitingHead = useRef<HTMLHeadingElement>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const [o, p, a, s, w] = await Promise.all([
        api.getMemory(),
        api.listPendingMemories(),
        api.listMemories({}),
        api.listMemories(filter),
        api.listWaitingMap(),
      ]);
      setOverview(o);
      setPending(p);
      setWaitingMap(w);
      setAll(a.items);
      setShown({ items: s.items, total: s.total });
    } catch (e) {
      setError(errorMessage(e));
    }
  }, [api, filter]);

  useEffect(() => {
    void load();
  }, [load]);

  const failed = (what: string) => (e: unknown) => toast({ tone: "error", title: `${what} ${errorMessage(e)}` });
  const filtering = filter.query !== undefined || filter.kind !== undefined || filter.subject !== undefined || filter.scope !== undefined;
  const subjects = [...new Set((all ?? []).map((m) => m.subject))].sort((a, b) => a.localeCompare(b));
  const projectsOrAccount = overview?.scopes ?? [];

  if (error !== null && overview === null) {
    return (
      <section className="card" aria-labelledby="memory-h">
        <h2 id="memory-h">Settings</h2>
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" variant="secondary" onClick={() => void load()}>
              Retry
            </Button>
          }
        >
          Couldn't load your memories. {error}
        </InlineMessage>
      </section>
    );
  }

  const setSettings = (enabled: boolean, auto: boolean, paid: boolean) =>
    api
      .setMemorySettings(enabled, auto, paid)
      .then(setOverview)
      .catch(failed("Couldn't change memory."));

  const keep = (m: MemoryItem) =>
    api
      .keepMemory(m.id)
      .then(() => {
        setAnnounce(`Kept “${short(m.text)}”`);
        return load();
      })
      .then(() => waitingHead.current?.focus())
      .catch(failed("Couldn't keep it."));

  const dismiss = (m: MemoryItem) =>
    api
      .dismissMemory(m.id)
      .then((u) => {
        setAnnounce("Suggestion dismissed");
        toast({
          tone: "info",
          title: "Suggestion dismissed",
          duration: UNDO_MS,
          action: {
            label: "Undo",
            onAction: () => void api.undoDismissMemories(u.undo).then(load).catch(failed("Couldn't undo.")),
          },
        });
        return load();
      })
      .catch(failed("Couldn't dismiss it."));

  const dismissAll = () =>
    api
      .dismissAllMemories()
      .then((u) => {
        toast({
          tone: "info",
          title: `${u.count} ${u.count === 1 ? "suggestion" : "suggestions"} dismissed`,
          duration: UNDO_MS,
          action: {
            label: "Undo",
            onAction: () => void api.undoDismissMemories(u.undo).then(load).catch(failed("Couldn't undo.")),
          },
        });
        return load();
      })
      .then(() => listHead.current?.focus())
      .catch(failed("Couldn't dismiss them."));

  const remove = (m: MemoryItem) =>
    api
      .deleteMemory(m.id)
      .then((u) => {
        setWhyId(null);
        setAnnounce("Memory deleted");
        toast({
          tone: "info",
          title: "Memory deleted",
          duration: UNDO_MS,
          action: {
            label: "Undo",
            onAction: () => void api.restoreMemory(u.undo).then(load).catch(failed("Couldn't undo.")),
          },
        });
        return load();
      })
      .then(() => listHead.current?.focus())
      .catch(failed("Couldn't delete it."));

  const deleteAll = async () => {
    const u = await api.deleteAllMemories();
    setConfirmAll(false);
    toast({
      tone: "info",
      title: `${u.count} ${u.count === 1 ? "memory" : "memories"} deleted, and the people, organisations and projects in them`,
      duration: UNDO_MS,
      action: {
        label: "Undo",
        onAction: () =>
          void api
            .restoreAllMemories(u.undo)
            .then((r) => {
              if (r.left_out > 0)
                toast({ tone: "warning", title: `${r.left_out} could not be brought back, because what they came from was deleted.` });
              return load();
            })
            .catch(failed("Couldn't undo.")),
      },
    });
    await load();
  };

  const exportAll = () =>
    api
      .exportMemories()
      .then((path) => {
        if (path !== null) toast({ tone: "success", title: "Memories exported" });
      })
      .catch(failed("Couldn't export."));

  const save = async (id: string | null, input: MemoryInput) => {
    if (id === null) await api.addMemory(input);
    else await api.editMemory(id, input);
    setForm(null);
    await load();
  };

  const rows = shown?.items ?? [];
  const waitingCount = pending.length + waitingMap.links.length + waitingMap.merges.length;
  const mapChanged = async () => {
    setMapVersion((v) => v + 1);
    await load();
  };
  const off = overview !== null && !overview.enabled;

  return (
    <>
      {off && (
        <InlineMessage
          tone="info"
          action={
            <Button size="sm" variant="secondary" onClick={() => void setSettings(true, overview.remember_automatically, overview.from_paid_models)}>
              Turn on
            </Button>
          }
        >
          Memory is off. Chats don't read or add memories.
        </InlineMessage>
      )}

      <section className="card" aria-labelledby="memory-h">
        <h2 id="memory-h">Settings</h2>
        {overview === null ? (
          <Skeleton kind="block" />
        ) : (
          <>
            <Switch
              label="Use memory"
              description="Chats can use what's below and suggest new things to remember. Turned off, chats neither read nor add memories. What's here stays until you delete it."
              checked={overview.enabled}
              onCheckedChange={(v) => void setSettings(v, overview.remember_automatically, overview.from_paid_models)}
            />
            <Switch
              label="Remember without asking"
              description="Save what Almend learns from your own messages straight away, instead of waiting for you. Anything learned from mail, web pages or files other people wrote always waits."
              checked={overview.remember_automatically}
              disabled={!overview.enabled}
              onCheckedChange={(v) => void setSettings(overview.enabled, v, overview.from_paid_models)}
            />
            <Switch
              label="Suggest memories with paid models"
              description="After each answer, Almend checks it for things worth remembering. With a model you pay for per use, that's one more request each time. Models on your computer always do this."
              checked={overview.from_paid_models}
              disabled={!overview.enabled}
              onCheckedChange={(v) => void setSettings(overview.enabled, overview.remember_automatically, v)}
            />
            <p className="dn-help">Almend never saves health details, money matters, ID numbers or passwords.</p>
          </>
        )}
      </section>

      {waitingCount > 0 && (
        <section className="card" aria-labelledby="memory-waiting-h">
          <div className="card-head">
            <h2 id="memory-waiting-h" ref={waitingHead} tabIndex={-1}>
              Waiting for you
            </h2>
            <Badge tone="neutral">{waitingCount}</Badge>
          </div>
          <p className="dn-help">Almend thinks these are worth remembering. Nothing is used until you keep it.</p>
          {pending.map((m) =>
            form?.kind === "edit" && form.id === m.id ? (
              <MemoryForm key={m.id} item={m} scopes={projectsOrAccount} onSave={(i) => save(m.id, i)} onCancel={() => setForm(null)} />
            ) : (
              <div className="row" key={m.id} data-testid="memory-waiting-row">
                <div className="row-main">
                  <span className="row-title memory-text">{m.text}</span>
                  <span className="dn-help">{[KIND_LABEL[m.kind], m.subject].join(" · ")}</span>
                  <span className="dn-help">
                    {m.source === undefined ? "Suggested by Almend" : `From your ${m.source.kind === "file" ? "file" : "chat"} “${m.source.title}”, ${when(m.source.at)}`}
                  </span>
                  {m.third_party && (
                    <span className="dn-help">
                      <Badge tone="warning">From someone else</Badge> Learned from something someone else wrote. It can only describe what they said.
                    </span>
                  )}
                </div>
                <div className="row-actions">
                  <Button size="sm" variant="secondary" aria-label={`Keep “${short(m.text)}”`} onClick={() => void keep(m)}>
                    Keep
                  </Button>
                  <Button size="sm" variant="ghost" aria-label={`Edit “${short(m.text)}”`} onClick={() => setForm({ kind: "edit", id: m.id })}>
                    Edit
                  </Button>
                  <Button size="sm" variant="ghost" aria-label={`Dismiss “${short(m.text)}”`} onClick={() => void dismiss(m)}>
                    Dismiss
                  </Button>
                </div>
              </div>
            ),
          )}
          <WaitingMapRows api={api} waiting={waitingMap} onChanged={mapChanged} />
          {pending.length > 0 && (
            <div>
              <Button size="sm" variant="ghost" onClick={() => void dismissAll()}>
                Dismiss all
              </Button>
            </div>
          )}
        </section>
      )}

      <Tabs label="Memory views" idBase="memory-tabs" items={TABS} value={tab} onChange={setTab} />
      {tab !== "memories" ? (
        <div {...tabPanelProps("memory-tabs", tab)}>
          <MapTab
            api={api}
            kind={tab}
            overview={overview}
            version={mapVersion}
            onChanged={() => void mapChanged()}
            onOpenMemories={(subject) => {
              setFilter({ subject });
              setTab("memories");
            }}
          />
        </div>
      ) : (
        <div {...tabPanelProps("memory-tabs", "memories")}>
      <section className="card" aria-labelledby="memory-list-h">
        <div className="card-head">
          <h2 id="memory-list-h" ref={listHead} tabIndex={-1}>
            What Almend remembers
          </h2>
          <div className="row-actions">
            <Button size="sm" variant="secondary" icon={<Plus {...ICON} aria-hidden="true" />} onClick={() => setForm({ kind: "new" })}>
              Add memory
            </Button>
            <DropdownMenu
              label="More for memory"
              trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
              entries={[
                { kind: "item", label: "Export memories", failure: "Couldn't export", run: exportAll },
                { kind: "separator" },
                { kind: "item", label: "Delete all memories", danger: true, icon: <Trash2 {...ICON} aria-hidden="true" />, failure: "Couldn't delete", run: () => setConfirmAll(true) },
              ]}
            />
          </div>
        </div>

        <Toolbar
          overview={overview}
          subjects={subjects}
          filter={filter}
          onChange={setFilter}
        />
        <p className="dn-help" role="status" aria-live="polite" data-testid="memory-count">
          {shown === null ? "" : filtering ? `${rows.length} of ${shown.total} match` : `${shown.total} ${shown.total === 1 ? "memory" : "memories"}`}
        </p>
        <div className="dn-visually-hidden" role="status" aria-live="polite">
          {announce}
        </div>

        {form?.kind === "new" && overview !== null && (
          <MemoryForm item={null} scopes={projectsOrAccount} onSave={(i) => save(null, i)} onCancel={() => setForm(null)} />
        )}

        {shown === null ? (
          <div aria-busy="true">
            {[0, 1, 2].map((i) => (
              <div className="row" key={i}>
                <Skeleton width="70%" />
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
            Couldn't load your memories. {error}
          </InlineMessage>
        ) : shown.total === 0 && form === null ? (
          <EmptyState
            title="Nothing remembered yet"
            action={
              <Button variant="secondary" onClick={() => setForm({ kind: "new" })}>
                Add memory
              </Button>
            }
          >
            Say “remember that …” in a chat, or keep a suggestion. You can also add one here.
          </EmptyState>
        ) : rows.length === 0 && filtering ? (
          <EmptyState
            title="No memories match these filters."
            action={
              <Button variant="ghost" onClick={() => setFilter({})}>
                Clear filters
              </Button>
            }
          >
            Try other words, or clear the filters.
          </EmptyState>
        ) : (
          rows.map((m) =>
            form?.kind === "edit" && form.id === m.id ? (
              <MemoryForm key={m.id} item={m} scopes={projectsOrAccount} onSave={(i) => save(m.id, i)} onCancel={() => setForm(null)} />
            ) : (
              <MemoryRow
                key={m.id}
                m={m}
                onWhy={() => setWhyId(m.id)}
                onEdit={() => setForm({ kind: "edit", id: m.id })}
                onDelete={() => void remove(m)}
              />
            ),
          )
        )}
      </section>
        </div>
      )}

      {whyId !== null && (
        <WhyPanel
          api={api}
          id={whyId}
          onClose={() => setWhyId(null)}
          onEdit={(m) => {
            setWhyId(null);
            setForm({ kind: "edit", id: m.id });
          }}
          onDelete={(m) => void remove(m)}
          onKept={(m) => {
            setAnnounce(`Kept “${short(m.text)}”`);
            void load();
          }}
          onOpenSource={onOpenSource}
        />
      )}

      <ConfirmDialog
        open={confirmAll}
        onOpenChange={setConfirmAll}
        title="Delete all memories?"
        confirmLabel="Delete all memories"
        onConfirm={() => void deleteAll().catch(failed("Couldn't delete."))}
      >
        <p>
          This deletes everything Almend remembers about you and your projects, the suggestions waiting for you, and the people,
          organisations and projects in them. Add-on memories stay: each add-on's page deletes its own. You can undo this for a few
          seconds.
        </p>
      </ConfirmDialog>
    </>
  );
}

function Toolbar({
  overview,
  subjects,
  filter,
  onChange,
}: {
  overview: MemoryOverview | null;
  subjects: string[];
  filter: MemoryFilter;
  onChange: (f: MemoryFilter) => void;
}) {
  const id = useId();
  const set = (patch: { [K in keyof MemoryFilter]?: MemoryFilter[K] | undefined }) => {
    const merged: Record<string, string | undefined> = { ...filter, ...patch };
    const next: Record<string, string> = {};
    for (const [k, v] of Object.entries(merged)) if (v !== undefined && v !== "") next[k] = v;
    onChange(next as MemoryFilter);
  };
  return (
    <div className="filter-bar">
      <SearchField
        wide
        label="Search memories"
        value={filter.query ?? ""}
        onChange={(e) => set({ query: e.target.value })}
        onKeyDown={(e) => {
          if (e.key === "Escape") set({ query: "" });
        }}
      />
      <div className="dn-field">
        <label htmlFor={`${id}-kind`}>Kind</label>
        <Select
          id={`${id}-kind`}
          value={filter.kind ?? ""}
          groups={[{ label: "Kind", options: KINDS }]}
          placeholder="All kinds"
          emptyText="No kinds"
          onValueChange={(v) => set({ kind: v === "" ? undefined : (v as MemoryKind) })}
        />
      </div>
      <div className="dn-field">
        <label htmlFor={`${id}-about`}>About</label>
        <Select
          id={`${id}-about`}
          value={filter.subject ?? ""}
          groups={[{ label: "About", options: subjects.map((s) => ({ value: s, label: s })) }]}
          placeholder="Everyone"
          emptyText="Nothing yet"
          onValueChange={(v) => set({ subject: v === "" ? undefined : v })}
        />
      </div>
      <div className="dn-field">
        <label htmlFor={`${id}-where`}>Where</label>
        <Select
          id={`${id}-where`}
          value={filter.scope ?? ""}
          groups={[
            {
              label: "Where",
              options: (overview?.scopes ?? []).map((s) => ({ value: s.scope, label: s.scope === "account" ? "Account" : s.label })),
            },
          ]}
          placeholder="Everywhere"
          emptyText="No places"
          onValueChange={(v) => set({ scope: v === "" ? undefined : v })}
        />
      </div>
    </div>
  );
}

function MemoryRow({ m, onWhy, onEdit, onDelete }: { m: MemoryItem; onWhy: () => void; onEdit: () => void; onDelete: () => void }) {
  // One line each; the whole memory and where it came from only when asked for. The full
  // content of every memory is in "Export memories".
  const [more, setMore] = useState(false);
  const name = short(m.text);
  return (
    <div className="row" data-testid="memory-row">
      <div className="row-main">
        <span className={`row-title memory-text${more ? "" : " memory-oneline"}`}>{m.text}</span>
        <MemoryTags m={m} />
        {more && <span className="dn-help">{helpLine(m)}</span>}
        {more && m.source?.kind === "message" && (
          <span className="dn-help">{m.source.quote !== undefined ? `“${short(m.source.quote.text)}” in ${m.source.title}` : `From ${m.source.title}`}</span>
        )}
        <span>
          <Button size="sm" variant="ghost" aria-expanded={more} onClick={() => setMore(!more)}>
            {more ? "Hide details" : "Show details"}
            <span className="dn-visually-hidden"> of “{name}”</span>
          </Button>
        </span>
      </div>
      <div className="row-actions">
        <IconButton label={`Why Almend remembers “${name}”`} onClick={onWhy}>
          <BookmarkCheck {...ICON} aria-hidden="true" />
        </IconButton>
        <DropdownMenu
          label={`More for “${name}”`}
          trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
          entries={[
            { kind: "item", label: "Edit", icon: <Pencil {...ICON} aria-hidden="true" />, failure: "Couldn't edit", run: onEdit },
            { kind: "item", label: "Delete", danger: true, icon: <Trash2 {...ICON} aria-hidden="true" />, failure: "Couldn't delete", run: onDelete },
          ]}
        />
      </div>
    </div>
  );
}

function MemoryForm({
  item,
  scopes,
  onSave,
  onCancel,
}: {
  item: MemoryItem | null;
  scopes: MemoryOverview["scopes"];
  onSave: (input: MemoryInput) => Promise<void>;
  onCancel: () => void;
}) {
  const id = useId();
  const [text, setText] = useState(item?.text ?? "");
  const [kind, setKind] = useState<MemoryKind>(item?.kind ?? "fact");
  const [subject, setSubject] = useState(item?.subject ?? "About you");
  const [scope, setScope] = useState(item?.scope ?? "account");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => box.current?.focus(), []);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await onSave({ text, kind, subject, scope });
    } catch (e) {
      setError(`Couldn't save. ${errorMessage(e)}`);
      setBusy(false);
    }
  };

  return (
    <form
      className="row row-form memory-form"
      aria-label={item === null ? "Add memory" : "Edit memory"}
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") onCancel();
      }}
    >
      <div className="dn-field">
        <label htmlFor={`${id}-text`}>Memory</label>
        <textarea id={`${id}-text`} ref={box} rows={3} value={text} onChange={(e) => setText(e.target.value)} />
      </div>
      <div className="memory-form-row">
        <div className="dn-field">
          <label htmlFor={`${id}-kind`}>Kind</label>
          <Select
            id={`${id}-kind`}
            value={kind}
            groups={[{ label: "Kind", options: KINDS }]}
            placeholder="Kind"
            emptyText="No kinds"
            onValueChange={(v) => v !== "" && setKind(v as MemoryKind)}
          />
        </div>
        <TextField label="About" value={subject} onChange={(e) => setSubject(e.target.value)} />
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
        <Button type="submit" size="sm" variant="primary" loading={busy} disabled={text.trim() === ""}>
          Save
        </Button>
        <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

/** Why: a non-modal panel on the right, so the list stays in view. */
function WhyPanel({
  api,
  id,
  onClose,
  onEdit,
  onDelete,
  onKept,
  onOpenSource,
}: {
  api: Api;
  id: string;
  onClose: () => void;
  onEdit: (m: MemoryItem) => void;
  onDelete: (m: MemoryItem) => void;
  /** The person kept a memory whose source changed or went. */
  onKept: (m: MemoryItem) => void;
  onOpenSource?: ((chat: string, message: string, quote: string) => void) | undefined;
}) {
  const [why, setWhy] = useState<MemoryWhy | null>(null);
  const [error, setError] = useState<string | null>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const opener = useRef<Element | null>(document.activeElement);

  useEffect(() => {
    let alive = true;
    api
      .memoryWhy(id)
      .then((w) => alive && setWhy(w))
      .catch((e: unknown) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api, id]);
  useEffect(() => title.current?.focus(), []);
  const close = () => {
    onClose();
    requestAnimationFrame(() => (opener.current as HTMLElement | null)?.focus?.());
  };

  const keepSource = (m: MemoryItem) =>
    api
      .keepMemorySource(m.id)
      .then(() => api.memoryWhy(id))
      .then((w) => {
        setWhy(w);
        onKept(w.memory);
      })
      .catch((e: unknown) => setError(errorMessage(e)));

  const m = why?.memory;
  return (
    <aside
      className="memory-why"
      role="dialog"
      aria-modal="false"
      aria-labelledby="memory-why-h"
      onKeyDown={(e) => {
        if (e.key === "Escape") close();
      }}
    >
      <div className="card-head">
        <h2 id="memory-why-h" ref={title} tabIndex={-1}>
          Why Almend remembers this
        </h2>
        <IconButton label="Close" onClick={close}>
          <X {...ICON} aria-hidden="true" />
        </IconButton>
      </div>
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      {why === null && error === null && <Skeleton kind="block" />}
      {why !== null && m !== undefined && (
        <>
          <section aria-label="The memory">
            <p className="memory-text">{m.text}</p>
            <p className="dn-help">{[KIND_LABEL[m.kind], m.subject, m.scope_label].join(" · ")}</p>
            <MemoryTags m={m} inWhy />
          </section>
          {m.source_check !== "found" && (
            <InlineMessage
              tone="warning"
              action={
                <>
                  <Button size="sm" variant="secondary" onClick={() => void keepSource(m)}>
                    Keep
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => onDelete(m)}>
                    Delete
                  </Button>
                </>
              }
            >
              {m.source_check === "changed"
                ? "Source changed: the message it came from no longer has these words, for example after an edit."
                : "Source gone: the message it came from isn't in the chat any more, for example after Regenerate or an edit."}{" "}
              Almend doesn't use this memory in chats until you keep or delete it.
            </InlineMessage>
          )}
          <section aria-labelledby="memory-why-src">
            <h3 id="memory-why-src">Where it came from</h3>
            {why.sources.length === 0 ? (
              <p className="dn-help">Almend has no source for this.</p>
            ) : (
              <ul className="memory-sources">
                {why.sources.map((s) => (
                  <li key={`${s.kind}:${s.title}:${s.at}`}>
                    {s.kind === "file" ? <FileText {...ICON} aria-hidden="true" /> : <MessageSquare {...ICON} aria-hidden="true" />}
                    <WhySource s={s} edited={m.edited_at !== undefined} kept={m.kept_at !== undefined} onOpen={onOpenSource} />
                  </li>
                ))}
              </ul>
            )}
          </section>
          <section aria-labelledby="memory-why-who">
            <h3 id="memory-why-who">Who wrote it</h3>
            <p>{who(m)}</p>
          </section>
          <section aria-labelledby="memory-why-since">
            <h3 id="memory-why-since">True since</h3>
            <p>{day(m.valid_from)}</p>
            {why.versions.length > 0 && (
              <>
                <h3>Earlier versions</h3>
                <ul>
                  {why.versions.map((v) => (
                    <li key={`${v.valid_from}:${v.valid_to}`}>
                      Until {day(v.valid_to)}: {v.text}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </section>
          <section aria-labelledby="memory-why-used">
            <h3 id="memory-why-used">Last used</h3>
            <p>{why.last_used_at === undefined ? "Not used yet" : when(why.last_used_at)}</p>
          </section>
          <div className="row-actions">
            <Button size="sm" variant="ghost" onClick={() => onEdit(m)}>
              Edit
            </Button>
            <Button size="sm" variant="ghost" onClick={() => onDelete(m)}>
              Delete
            </Button>
          </div>
        </>
      )}
    </aside>
  );
}

/** One source in Why: the quote as written, the chat and date, and Open in chat (ADR-0046). */
function WhySource({
  s,
  edited,
  kept,
  onOpen,
}: {
  s: MemorySource;
  edited: boolean;
  /** Kept after its source changed or went: its quote was cleared on purpose. */
  kept: boolean;
  onOpen?: ((chat: string, message: string, quote: string) => void) | undefined;
}) {
  const message = s.kind === "message";
  const chat = s.conversation_id;
  const id = s.message_id;
  return (
    <div className="memory-source">
      {s.quote !== undefined && (
        <figure className="memory-quote">
          <blockquote className="web-sources-quote">“{s.quote.text}”</blockquote>
          {edited && <figcaption className="dn-help">The words the memory first came from, before your edit.</figcaption>}
        </figure>
      )}
      {message && s.quote === undefined && !edited && !kept && (
        <>
          <span>
            <Badge tone="neutral">No quote kept</Badge>
          </span>
          <p className="dn-help">This memory is older than quotes in Almend, so only the chat is known.</p>
        </>
      )}
      <span>{sourceLine(s)}</span>
      {s.gone ? (
        <>
          <span>
            <Badge tone="warning">Source gone</Badge>
          </span>
          <p className="dn-help">
            This message isn't in the chat any more, for example after Regenerate or an edit.
            {s.quote !== undefined && " The quote above is the copy Almend kept."}
          </p>
        </>
      ) : (
        message &&
        chat !== undefined &&
        id !== undefined &&
        onOpen !== undefined && (
          <span>
            <Button size="sm" variant="ghost" onClick={() => onOpen(chat, id, s.quote?.text ?? "")}>
              Open in chat
              <span className="dn-visually-hidden"> “{s.title}”</span>
            </Button>
          </span>
        )
      )}
    </div>
  );
}

/**
 * The tags beside a memory on its row, shown even when the row is collapsed. In Why
 * (`inWhy`) only From someone else, Edited and Kept sit beside the memory: Source changed and
 * Source gone are said in a notice with Keep and Delete, and No quote kept with its source.
 */
function MemoryTags({ m, inWhy = false }: { m: MemoryItem; inWhy?: boolean }) {
  const s = m.source;
  const gone = !inWhy && m.source_check === "gone";
  const changed = !inWhy && m.source_check === "changed";
  const noQuote = !inWhy && s?.kind === "message" && s.quote === undefined && m.edited_at === undefined && m.kept_at === undefined;
  if (!m.third_party && !gone && !changed && m.edited_at === undefined && m.kept_at === undefined && !noQuote) return null;
  return (
    <span className="dn-help memory-tags">
      {m.third_party && <Badge tone="warning">From someone else</Badge>}
      {gone && <Badge tone="warning">Source gone</Badge>}
      {changed && <Badge tone="warning">Source changed</Badge>}
      {m.edited_at !== undefined && (
        <Badge tone="neutral" icon={<Pencil {...ICON} aria-hidden="true" />}>
          Edited · {day(m.edited_at)}
        </Badge>
      )}
      {m.kept_at !== undefined && <Badge tone="neutral">Kept · {day(m.kept_at)}</Badge>}
      {noQuote && <Badge tone="neutral">No quote kept</Badge>}
    </span>
  );
}

function sourceLine(s: MemorySource): string {
  return `${s.title}, ${day(s.at)}`;
}

function who(m: MemoryItem): string {
  if (m.said_by_you) return "You";
  const model = m.created_by.startsWith("model:") ? m.created_by.slice("model:".length).replace("@", " (memory prompt ") + ")" : m.created_by;
  return m.kept_by_you ? `Suggested by ${model} and kept by you` : `Suggested by ${model}`;
}
