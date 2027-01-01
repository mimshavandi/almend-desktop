import * as RMenu from "@radix-ui/react-dropdown-menu";
import { ChevronDown, MoreHorizontal, Plus, Trash2, X } from "lucide-react";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type AggregateOp,
  type DefinitionFileView,
  type DefinitionFilter,
  type DefinitionInput,
  type DefinitionStatus,
  type DefinitionTarget,
  type DefinitionView,
  type DefinitionsView,
  type FilterOp,
  type Id,
} from "../ipc/types";
import { DropdownMenu } from "./DropdownMenu";
import {
  Badge,
  Button,
  EmptyState,
  ICON,
  IconButton,
  InlineMessage,
  SEARCH_INPUT,
  Select,
  Skeleton,
  TextField,
} from "./primitives";
import { useToast } from "./toast";

/**
 * A project's data definitions (DataDefinitions in the Design System):
 * terms, metrics (data.aggregate queries) and joins, draft or confirmed. Only the person adds,
 * edits or confirms here; the model can only suggest, in the chat.
 */

type Kind = "term" | "metric" | "join";
type Show = "all" | "drafts" | Kind;

const OPS: { value: AggregateOp; label: string }[] = [
  { value: "sum", label: "Sum" },
  { value: "mean", label: "Mean" },
  { value: "median", label: "Median" },
  { value: "min", label: "Minimum" },
  { value: "max", label: "Maximum" },
  { value: "count", label: "Count rows" },
];
const FILTER_OPS: { value: FilterOp; label: string }[] = [
  { value: "is", label: "is" },
  { value: "is_not", label: "is not" },
  { value: "contains", label: "contains" },
  { value: "at_least", label: "at least" },
  { value: "at_most", label: "at most" },
  { value: "above", label: "above" },
  { value: "below", label: "below" },
];
const KIND_LABEL: Record<Kind, string> = {
  term: "Term",
  metric: "Metric",
  join: "Join",
};

function when(ms: number): string {
  return new Date(ms).toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
  });
}

/**
 * "Confirmed by you, 1 Dec · From your correction in “Q3 sales”", or for a draft
 * "Draft · Imported from shared.yaml, 1 Dec".
 */
function helpLine(d: DefinitionView): string {
  const from =
    d.source.kind === "correction"
      ? d.source.conversation_title !== undefined
        ? `From your correction in “${d.source.conversation_title}”`
        : "From your correction in a chat"
      : d.source.kind === "imported"
        ? `Imported from ${d.source.file ?? "a file"}`
        : "Added by you";
  return d.status === "confirmed"
    ? `Confirmed by you, ${when(d.set_at_ms)} · ${from}`
    : `Draft · ${from}, ${when(d.set_at_ms)}`;
}

type Load =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "ready"; value: DefinitionsView };

export function DataDefinitions({
  api,
  projectId,
}: {
  api: Api;
  projectId: Id;
}) {
  const toast = useToast();
  const [data, setData] = useState<Load>({ kind: "loading" });
  const [search, setSearch] = useState("");
  const [show, setShow] = useState<Show>("all");
  /** The row being edited (its id), or a new one of this kind. */
  const [editing, setEditing] = useState<{ id: Id | null; kind: Kind } | null>(
    null,
  );
  const [openVersions, setOpenVersions] = useState<Id | null>(null);
  const headingId = useId();
  const showId = useId();
  const headingRef = useRef<HTMLHeadingElement>(null);
  const [announce, setAnnounce] = useState("");

  const load = useCallback(async () => {
    setData({ kind: "loading" });
    try {
      setData({ kind: "ready", value: await api.listDefinitions(projectId) });
    } catch (e) {
      setData({ kind: "error", message: errorMessage(e) });
    }
  }, [api, projectId]);

  useEffect(() => {
    setEditing(null);
    void load();
  }, [load]);

  const replace = (d: DefinitionView) =>
    setData((s) =>
      s.kind === "ready"
        ? {
            kind: "ready",
            value: {
              ...s.value,
              definitions: s.value.definitions.some((x) => x.id === d.id)
                ? s.value.definitions.map((x) => (x.id === d.id ? d : x))
                : [...s.value.definitions, d],
            },
          }
        : s,
    );

  const confirm = async (d: DefinitionView, status: DefinitionStatus) => {
    try {
      replace(await api.setDefinitionStatus(projectId, d.id, status));
      setAnnounce(
        status === "confirmed"
          ? `${d.name} confirmed`
          : `${d.name} marked as draft`,
      );
    } catch (e) {
      toast({
        tone: "error",
        title: `Couldn't change “${d.name}”. ${errorMessage(e)}`,
      });
    }
  };

  const remove = async (d: DefinitionView) => {
    let undo: Id;
    try {
      undo = (await api.deleteDefinition(projectId, d.id)).undo;
    } catch (e) {
      toast({
        tone: "error",
        title: `Couldn't delete “${d.name}”. ${errorMessage(e)}`,
      });
      return;
    }
    setData((s) =>
      s.kind === "ready"
        ? {
            kind: "ready",
            value: {
              ...s.value,
              definitions: s.value.definitions.filter((x) => x.id !== d.id),
            },
          }
        : s,
    );
    headingRef.current?.focus();
    toast({
      tone: "info",
      title: "Definition deleted",
      duration: 10_000,
      action: {
        label: "Undo",
        onAction: () => {
          void api
            .restoreDefinition(projectId, undo)
            .then(replace)
            .catch((e: unknown) =>
              toast({
                tone: "error",
                title: `Couldn't restore the definition. ${errorMessage(e)}`,
              }),
            );
        },
      },
    });
  };

  const ready = data.kind === "ready" ? data.value : null;
  const noFiles = ready !== null && ready.files.length === 0;
  const all = ready?.definitions ?? [];
  const shown = useMemo(() => {
    const q = search.trim().toLowerCase();
    return all
      .filter(
        (d) =>
          show === "all" ||
          (show === "drafts" ? d.status === "draft" : d.kind === show),
      )
      .filter(
        (d) =>
          q === "" ||
          d.name.toLowerCase().includes(q) ||
          d.synonyms.some((s) => s.toLowerCase().includes(q)) ||
          (d.description ?? "").toLowerCase().includes(q),
      )
      .sort((a, b) =>
        a.status === b.status
          ? a.name.localeCompare(b.name)
          : a.status === "draft"
            ? -1
            : 1,
      );
  }, [all, search, show]);

  const filtered = search.trim() !== "" || show !== "all";

  return (
    <section
      className="card"
      aria-labelledby={headingId}
      data-testid="project-definitions"
    >
      <div className="project-section-head">
        <div className="df-title">
          <h2 id={headingId} ref={headingRef} tabIndex={-1}>
            Definitions
          </h2>
          {ready !== null && <Badge>{String(all.length)}</Badge>}
        </div>
        <AddMenu
          disabled={noFiles || ready === null}
          onAdd={(kind) => setEditing({ id: null, kind })}
        />
      </div>
      <p className="dn-help">
        What this project's words and figures mean. Chats use confirmed ones as
        written and say when one is a draft. Almend only suggests changes;
        nothing is saved until you OK it.
      </p>
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>

      {data.kind === "loading" && (
        <ul
          className="project-list"
          aria-busy="true"
          aria-label="Loading definitions"
        >
          {[55, 40].map((w) => (
            <li key={w} className="project-file">
              <Skeleton width={`${w}%`} />
            </li>
          ))}
        </ul>
      )}
      {data.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void load()}>
              Retry
            </Button>
          }
        >
          Couldn't load the definitions. {data.message}
        </InlineMessage>
      )}
      {noFiles && all.length === 0 && (
        <p className="dn-help project-empty">
          Add a CSV or spreadsheet to this project to define its terms and
          figures.
        </p>
      )}

      {ready !== null && editing !== null && editing.id === null && (
        <DefinitionForm
          files={ready.files}
          kind={editing.kind}
          initial={null}
          onCancel={() => setEditing(null)}
          onSave={async (input) => {
            const d = await api.saveDefinition(projectId, null, input);
            replace(d);
            setEditing(null);
            setAnnounce(`${d.name} saved`);
          }}
        />
      )}

      {ready !== null && all.length === 0 && !noFiles && editing === null && (
        <EmptyState
          title="No definitions yet"
          action={
            <Button
              icon={<Plus {...ICON} aria-hidden="true" />}
              onClick={() => setEditing({ id: null, kind: "metric" })}
            >
              Add definition
            </Button>
          }
        >
          Say what a word means in a chat (“revenue excludes refunds”) and
          Almend will suggest saving it, or add one here.
        </EmptyState>
      )}

      {ready !== null && all.length > 0 && (
        <>
          <div className="df-toolbar">
            <input
              className="df-search"
              type="search"
              {...SEARCH_INPUT}
              placeholder="Search definitions"
              aria-label="Search definitions"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onKeyDown={(e) => {
                // Clearing the search is all this Esc does: the page around it must not also go back.
                if (e.key === "Escape" && search !== "") {
                  e.preventDefault();
                  setSearch("");
                }
              }}
            />
            <label htmlFor={showId} className="dn-visually-hidden">
              Show
            </label>
            <Select
              id={showId}
              value={show === "all" ? "" : show}
              placeholder="All"
              emptyText=""
              groups={[
                {
                  label: "Show",
                  options: [
                    { value: "drafts", label: "Drafts" },
                    { value: "term", label: "Terms" },
                    { value: "metric", label: "Metrics" },
                    { value: "join", label: "Joins" },
                  ],
                },
              ]}
              onValueChange={(v) => setShow(v === "" ? "all" : (v as Show))}
            />
          </div>
          {filtered && (
            <p className="dn-help" role="status">
              {shown.length} of {all.length} match
            </p>
          )}
          {shown.length === 0 && (
            <p className="dn-help project-empty">
              No definitions match.{" "}
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setSearch("");
                  setShow("all");
                }}
              >
                Clear search
              </Button>
            </p>
          )}
          <ul className="project-list" aria-label="Definitions">
            {shown.map((d) =>
              editing?.id === d.id ? (
                <li key={d.id}>
                  <DefinitionForm
                    files={ready.files}
                    kind={d.kind}
                    initial={d}
                    onCancel={() => setEditing(null)}
                    onSave={async (input) => {
                      const saved = await api.saveDefinition(
                        projectId,
                        d.id,
                        input,
                      );
                      replace(saved);
                      setEditing(null);
                      setAnnounce(`${saved.name} saved`);
                    }}
                  />
                </li>
              ) : (
                <li
                  key={d.id}
                  className="row df-row"
                  data-testid="definition-row"
                >
                  <div className="row-main">
                    <span className="df-title">
                      <span className="row-title">{d.name}</span>
                      <Badge>{KIND_LABEL[d.kind]}</Badge>
                      {d.status === "draft" && (
                        <Badge tone="warning">Draft</Badge>
                      )}
                    </span>
                    <span className="df-plain">{d.words}</span>
                    {d.description !== null &&
                      d.description !== "" &&
                      d.words !== d.description && (
                        <span className="df-meaning">{d.description}</span>
                      )}
                    <span className="dn-help">{helpLine(d)}</span>
                  </div>
                  <div className="row-actions">
                    {d.status === "draft" && (
                      <Button
                        size="sm"
                        aria-label={`Confirm “${d.name}”`}
                        onClick={() => void confirm(d, "confirmed")}
                      >
                        Confirm
                      </Button>
                    )}
                    <DropdownMenu
                      label={`More for “${d.name}”`}
                      trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
                      entries={[
                        {
                          kind: "item",
                          label: "Edit",
                          failure: "Couldn't edit",
                          run: () => setEditing({ id: d.id, kind: d.kind }),
                        },
                        ...(d.status === "confirmed"
                          ? [
                              {
                                kind: "item" as const,
                                label: "Mark as draft",
                                failure: "Couldn't mark it as a draft",
                                run: () => confirm(d, "draft"),
                              },
                            ]
                          : []),
                        ...(d.versions.length > 0
                          ? [
                              {
                                kind: "item" as const,
                                label: "Earlier versions",
                                failure: "Couldn't show the versions",
                                run: () =>
                                  setOpenVersions((v) =>
                                    v === d.id ? null : d.id,
                                  ),
                              },
                            ]
                          : []),
                        { kind: "separator" },
                        {
                          kind: "item",
                          label: "Delete",
                          danger: true,
                          icon: <Trash2 {...ICON} aria-hidden="true" />,
                          failure: "Couldn't delete",
                          run: () => remove(d),
                        },
                      ]}
                    />
                  </div>
                  {d.unusable !== null && (
                    <div className="df-row-extra">
                      <InlineMessage
                        tone="warning"
                        action={
                          <Button
                            size="sm"
                            onClick={() =>
                              setEditing({ id: d.id, kind: d.kind })
                            }
                          >
                            Edit
                          </Button>
                        }
                      >
                        {d.unusable} Chats won't use this until you edit it.
                      </InlineMessage>
                    </div>
                  )}
                  {openVersions === d.id && d.versions.length > 0 && (
                    <div className="df-row-extra">
                      <ul
                        className="df-versions"
                        aria-label={`Earlier versions of “${d.name}”`}
                      >
                        {d.versions.map((v, i) => (
                          <li key={`${v.set_at_ms}-${i}`}>
                            <span className="dn-help">
                              Until {when(v.set_at_ms)}
                              {v.status === "draft" ? " (draft)" : ""}:
                            </span>{" "}
                            {v.name !== d.name ? `${v.name}: ` : ""}
                            {v.words}
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                </li>
              ),
            )}
          </ul>
        </>
      )}
    </section>
  );
}

function AddMenu({
  disabled,
  onAdd,
}: {
  disabled: boolean;
  onAdd: (k: Kind) => void;
}) {
  return (
    <RMenu.Root modal={false}>
      <RMenu.Trigger asChild disabled={disabled}>
        <Button
          icon={<Plus {...ICON} aria-hidden="true" />}
          disabled={disabled}
          aria-haspopup="menu"
        >
          Add definition <ChevronDown {...ICON} aria-hidden="true" />
        </Button>
      </RMenu.Trigger>
      <RMenu.Portal>
        <RMenu.Content className="dn-menu" align="end" sideOffset={4}>
          {(["term", "metric", "join"] as const).map((k) => (
            <RMenu.Item
              key={k}
              className="dn-menu-item"
              onSelect={() => onAdd(k)}
            >
              <span>{KIND_LABEL[k]}</span>
            </RMenu.Item>
          ))}
        </RMenu.Content>
      </RMenu.Portal>
    </RMenu.Root>
  );
}

/** A visually hidden name for a Select whose visible label is shared or absent. */
function Hidden({ htmlFor, children }: { htmlFor: string; children: string }) {
  return (
    <label htmlFor={htmlFor} className="dn-visually-hidden">
      {children}
    </label>
  );
}

function ColumnSelect({
  id,
  label,
  files,
  file,
  value,
  onChange,
  numbersOnly,
  placeholder,
}: {
  id: string;
  label: string;
  files: DefinitionFileView[];
  file: string;
  value: string;
  onChange: (v: string) => void;
  numbersOnly?: boolean;
  placeholder: string;
}) {
  const cols = files.find((f) => f.file === file)?.columns ?? [];
  return (
    <div>
      <Hidden htmlFor={id}>{label}</Hidden>
      <Select
        id={id}
        value={value}
        placeholder={placeholder}
        emptyText="No columns"
        groups={[
          {
            label: file === "" ? "Choose a file first" : file,
            options: cols
              .filter((c) => numbersOnly !== true || c.kind === "number")
              .map((c) => ({
                value: c.name,
                label: c.name,
                hint: c.kind === "number" ? "number" : c.kind,
              })),
          },
        ]}
        onValueChange={onChange}
      />
    </div>
  );
}

function FileSelect({
  id,
  label,
  files,
  value,
  onChange,
}: {
  id: string;
  label: string;
  files: DefinitionFileView[];
  value: string;
  onChange: (v: string) => void;
}) {
  return (
    <div>
      <Hidden htmlFor={id}>{label}</Hidden>
      <Select
        id={id}
        value={value}
        placeholder="Choose a file"
        emptyText="No data files"
        groups={[
          {
            label: "Data files",
            options: files.map((f) => ({ value: f.file, label: f.file })),
          },
        ]}
        onValueChange={onChange}
      />
    </div>
  );
}

/** Words for the live preview, like the backend's (the backend's are what's saved and shown). */
function previewWords(kind: Kind, f: FormState): string {
  if (kind === "join")
    return `${f.file} ${f.column} matches ${f.toFile} ${f.toColumn}`;
  if (kind === "term")
    return f.column !== "" ? `the ${f.column} column in ${f.file}` : "";
  const op = OPS.find((o) => o.value === f.op)?.label ?? "";
  const figure =
    f.op === "count"
      ? `Count of rows in ${f.file}`
      : `${op} of ${f.measure} in ${f.file}`;
  const conds = f.filters
    .filter((c) => c.column !== "")
    .map(
      (c) =>
        `${c.column} ${FILTER_OPS.find((o) => o.value === c.op)?.label ?? c.op} ${c.value}`,
    );
  return conds.length === 0
    ? figure
    : `${figure}, where ${conds.join(" and ")}`;
}

interface FormState {
  name: string;
  synonyms: string;
  description: string;
  file: string;
  column: string;
  op: AggregateOp;
  measure: string;
  filters: DefinitionFilter[];
  toFile: string;
  toColumn: string;
  status: DefinitionStatus;
}

function initialForm(
  kind: Kind,
  d: DefinitionView | null,
  files: DefinitionFileView[],
): FormState {
  const first = files[0]?.file ?? "";
  const base: FormState = {
    name: d?.name ?? "",
    synonyms: (d?.synonyms ?? []).join(", "),
    description: d?.description ?? "",
    file: first,
    column: "",
    op: "sum",
    measure: "",
    filters: [],
    toFile: files[1]?.file ?? "",
    toColumn: "",
    // The owner's Q1: what the person writes starts confirmed.
    status: d?.status ?? "confirmed",
  };
  const t = d?.target;
  if (t === undefined) return base;
  if (t.kind === "term")
    return {
      ...base,
      file: t.column?.file ?? first,
      column: t.column?.column ?? "",
    };
  if (t.kind === "metric")
    return {
      ...base,
      file: t.file,
      op: t.query.op,
      measure: t.query.measure ?? "",
      filters: t.query.filters ?? [],
    };
  void kind;
  return {
    ...base,
    file: t.from.file,
    column: t.from.column,
    toFile: t.to.file,
    toColumn: t.to.column,
  };
}

function toInput(kind: Kind, f: FormState): DefinitionInput {
  const target: DefinitionTarget =
    kind === "term"
      ? f.column === ""
        ? { kind: "term" }
        : { kind: "term", column: { file: f.file, column: f.column } }
      : kind === "metric"
        ? {
            kind: "metric",
            file: f.file,
            query: {
              op: f.op,
              ...(f.op === "count" || f.measure === ""
                ? {}
                : { measure: f.measure }),
              filters: f.filters.filter((c) => c.column !== ""),
            },
          }
        : {
            kind: "join",
            from: { file: f.file, column: f.column },
            to: { file: f.toFile, column: f.toColumn },
          };
  return {
    name: f.name,
    synonyms: f.synonyms
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s !== ""),
    description: f.description.trim() === "" ? null : f.description,
    target,
    status: f.status,
  };
}

function DefinitionForm({
  files,
  kind,
  initial,
  onSave,
  onCancel,
}: {
  files: DefinitionFileView[];
  kind: Kind;
  initial: DefinitionView | null;
  onSave: (input: DefinitionInput) => Promise<void>;
  onCancel: () => void;
}) {
  const [f, setF] = useState<FormState>(() =>
    initialForm(kind, initial, files),
  );
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const nameRef = useRef<HTMLInputElement>(null);
  const ids = {
    file: useId(),
    column: useId(),
    op: useId(),
    measure: useId(),
    toFile: useId(),
    toColumn: useId(),
    status: useId(),
  };
  const headingId = useId();
  useEffect(() => nameRef.current?.focus(), []);
  const set = (p: Partial<FormState>) => {
    setError(null);
    setF((x) => ({ ...x, ...p }));
  };
  const title =
    initial === null
      ? `New ${KIND_LABEL[kind].toLowerCase()}`
      : `Edit “${initial.name}”`;

  const submit = async () => {
    setSaving(true);
    try {
      await onSave(toInput(kind, f));
    } catch (e) {
      // Nothing typed is lost: the form stays with the message.
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      className="df-form"
      aria-labelledby={headingId}
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          onCancel();
        }
      }}
      data-testid="definition-form"
    >
      <h3 id={headingId}>{title}</h3>
      <TextField
        ref={nameRef}
        label="Name"
        value={f.name}
        maxLength={120}
        onChange={(e) => set({ name: e.target.value })}
      />
      {kind === "term" && (
        <TextField
          label="Synonyms"
          help="Other words people use for it, separated by commas"
          value={f.synonyms}
          onChange={(e) => set({ synonyms: e.target.value })}
        />
      )}
      <TextField
        label="Meaning"
        value={f.description}
        maxLength={500}
        onChange={(e) => set({ description: e.target.value })}
      />

      {kind === "term" && (
        <div className="dn-field">
          <span className="df-label">Means the column (optional)</span>
          <div className="df-pair">
            <FileSelect
              id={ids.file}
              label="File"
              files={files}
              value={f.file}
              onChange={(v) => set({ file: v, column: "" })}
            />
            <ColumnSelect
              id={ids.column}
              label="Column"
              files={files}
              file={f.file}
              value={f.column}
              placeholder="No column"
              onChange={(v) => set({ column: v })}
            />
          </div>
        </div>
      )}

      {kind === "metric" && (
        <>
          <div className="dn-field">
            <span className="df-label">File</span>
            <FileSelect
              id={ids.file}
              label="File"
              files={files}
              value={f.file}
              onChange={(v) => set({ file: v, measure: "", filters: [] })}
            />
          </div>
          <div className="dn-field">
            <span className="df-label">Figure</span>
            <div className="df-pair">
              <div>
                <Hidden htmlFor={ids.op}>Operation</Hidden>
                <Select
                  id={ids.op}
                  value={f.op}
                  placeholder="Operation"
                  emptyText=""
                  groups={[{ label: "Operation", options: OPS }]}
                  onValueChange={(v) =>
                    set({ op: (v === "" ? "sum" : v) as AggregateOp })
                  }
                />
              </div>
              {f.op !== "count" && (
                <ColumnSelect
                  id={ids.measure}
                  label="Of column"
                  files={files}
                  file={f.file}
                  value={f.measure}
                  numbersOnly
                  placeholder="Of column"
                  onChange={(v) => set({ measure: v })}
                />
              )}
            </div>
            <span className="dn-field-help">
              Only number columns can be summed or averaged.
            </span>
          </div>
          <div className="dn-field">
            <span className="df-label">Only rows where</span>
            {f.filters.map((c, i) => (
              <div key={i} className="df-cond">
                <ColumnSelect
                  id={`${ids.column}-${i}`}
                  label={`Column of condition ${i + 1}`}
                  files={files}
                  file={f.file}
                  value={c.column}
                  placeholder="Column"
                  onChange={(v) =>
                    set({
                      filters: f.filters.map((x, j) =>
                        j === i ? { ...x, column: v } : x,
                      ),
                    })
                  }
                />
                <div>
                  <Hidden
                    htmlFor={`${ids.op}-c${i}`}
                  >{`Test of condition ${i + 1}`}</Hidden>
                  <Select
                    id={`${ids.op}-c${i}`}
                    value={c.op}
                    placeholder="Test"
                    emptyText=""
                    groups={[{ label: "Test", options: FILTER_OPS }]}
                    onValueChange={(v) =>
                      set({
                        filters: f.filters.map((x, j) =>
                          j === i
                            ? { ...x, op: (v === "" ? "is" : v) as FilterOp }
                            : x,
                        ),
                      })
                    }
                  />
                </div>
                <input
                  className="df-input"
                  aria-label={`Value of condition ${i + 1}`}
                  value={c.value}
                  onChange={(e) =>
                    set({
                      filters: f.filters.map((x, j) =>
                        j === i ? { ...x, value: e.target.value } : x,
                      ),
                    })
                  }
                />
                <IconButton
                  size="sm"
                  label={`Remove condition ${i + 1}${f.name !== "" ? ` of “${f.name}”` : ""}`}
                  onClick={() =>
                    set({ filters: f.filters.filter((_, j) => j !== i) })
                  }
                >
                  <X {...ICON} aria-hidden="true" />
                </IconButton>
              </div>
            ))}
            <div>
              <Button
                variant="ghost"
                size="sm"
                icon={<Plus {...ICON} aria-hidden="true" />}
                disabled={f.filters.length >= 20}
                onClick={() =>
                  set({
                    filters: [
                      ...f.filters,
                      { column: "", op: "is", value: "" },
                    ],
                  })
                }
              >
                Add condition
              </Button>
            </div>
          </div>
        </>
      )}

      {kind === "join" && (
        <>
          <div className="dn-field">
            <span className="df-label">First file and its column</span>
            <div className="df-pair">
              <FileSelect
                id={ids.file}
                label="First file"
                files={files}
                value={f.file}
                onChange={(v) => set({ file: v, column: "" })}
              />
              <ColumnSelect
                id={ids.column}
                label="Its column"
                files={files}
                file={f.file}
                value={f.column}
                placeholder="Column"
                onChange={(v) => set({ column: v })}
              />
            </div>
          </div>
          <div className="dn-field">
            <span className="df-label">Second file and its column</span>
            <div className="df-pair">
              <FileSelect
                id={ids.toFile}
                label="Second file"
                files={files}
                value={f.toFile}
                onChange={(v) => set({ toFile: v, toColumn: "" })}
              />
              <ColumnSelect
                id={ids.toColumn}
                label="Its column (second file)"
                files={files}
                file={f.toFile}
                value={f.toColumn}
                placeholder="Column"
                onChange={(v) => set({ toColumn: v })}
              />
            </div>
          </div>
        </>
      )}

      {kind !== "term" || f.column !== "" ? (
        <div className="df-preview" aria-live="polite">
          {previewWords(kind, f)}
        </div>
      ) : null}

      <fieldset className="df-radios" aria-describedby={ids.status}>
        <legend>Status</legend>
        <label>
          <input
            type="radio"
            name={`${ids.status}-r`}
            checked={f.status === "confirmed"}
            onChange={() => set({ status: "confirmed" })}
          />{" "}
          Confirmed
        </label>
        <label>
          <input
            type="radio"
            name={`${ids.status}-r`}
            checked={f.status === "draft"}
            onChange={() => set({ status: "draft" })}
          />{" "}
          Draft
        </label>
      </fieldset>
      <span id={ids.status} className="dn-help">
        Draft: chats may use it and will call it a draft.
      </span>
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      <div className="df-actions">
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button
          type="submit"
          variant="primary"
          loading={saving}
          disabled={saving}
        >
          Save
        </Button>
      </div>
    </form>
  );
}
