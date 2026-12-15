import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type ActivityApproval,
  type ActivityFilter,
  type ActivityResult,
  type ActivityRow,
  type ActivityView,
} from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { Badge, Button, EmptyState, InlineMessage, Select, Skeleton, Switch, TextField } from "./primitives";

const APPROVED_BY: Record<ActivityApproval, string> = {
  read: "Not asked (read)",
  always: "Always allowed",
  this_call: "You (this call)",
  chat_grant: "You (allowed for this chat)",
  held: "A held answer",
};

const RESULT: Record<ActivityResult, { label: string; tone: "success" | "warning" | "danger" }> = {
  done: { label: "Done", tone: "success" },
  refused: { label: "Refused", tone: "warning" },
  failed: { label: "Failed", tone: "danger" },
};

const NO_FILTER: ActivityFilter = { who_kind: null, outcome: null, text: null, before_id: null };

function whoLabel(r: ActivityRow): string {
  if (r.who.kind === "addon") return `Add-on · ${r.who.name}${r.who.job === null ? "" : ` · ${r.who.job}`}`;
  return r.chat_title === null ? "Chat" : `Chat · ${r.chat_title}`;
}

function service(r: ActivityRow): string {
  return r.server_id.replace(/^plugin:/, "");
}

function dayLabel(ms: number, now: Date): string {
  const d = new Date(ms);
  const same = (a: Date, b: Date) => a.toDateString() === b.toDateString();
  if (same(d, now)) return "Today";
  const y = new Date(now);
  y.setDate(y.getDate() - 1);
  if (same(d, y)) return "Yesterday";
  return d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

function timeLabel(ms: number): string {
  return new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

const SEARCH_DELAY_MS = 250;
const TOAST_MS = 4000;
const PREVIEW_CHARS = 80;

function preview(text: string): string {
  const one = text.replace(/\s+/g, " ");
  return one.length > PREVIEW_CHARS ? `${one.slice(0, PREVIEW_CHARS)}…` : one;
}

/**
 * Settings › Privacy › Activity (#897): a card of its own right below Privacy, with a
 * read-only list of what tools did, who asked and who allowed it. Kept 90 days on this
 * computer. The only way to remove entries is "Delete activity".
 */
export function ActivityLog({ api, now = () => new Date() }: { api: Api; now?: () => Date }) {
  const [filter, setFilter] = useState<ActivityFilter>(NO_FILTER);
  const [rows, setRows] = useState<ActivityRow[]>([]);
  const [view, setView] = useState<ActivityView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<Set<number>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [search, setSearch] = useState("");
  // Only the newest request may change what is shown: a late answer to an older filter, or
  // a "Show more" the filter has since left behind, is dropped.
  const seq = useRef(0);
  const deleteRef = useRef<HTMLButtonElement>(null);
  const filtered = filter.who_kind !== null || filter.outcome !== null || (filter.text ?? "") !== "";

  const load = useCallback(
    async (f: ActivityFilter, append: boolean) => {
      const mine = ++seq.current;
      setLoading(true);
      try {
        const v = await api.listActivity(f);
        if (mine !== seq.current) return;
        setView(v);
        setRows((prev) => (append ? [...prev, ...v.entries] : v.entries));
        setError(null);
      } catch (e) {
        if (mine === seq.current) setError(errorMessage(e));
      } finally {
        if (mine === seq.current) setLoading(false);
      }
    },
    [api],
  );

  // The search waits for a pause in typing before it asks.
  useEffect(() => {
    const t = setTimeout(
      () => setFilter((f) => ((f.text ?? "") === search ? f : { ...f, text: search === "" ? null : search })),
      SEARCH_DELAY_MS,
    );
    return () => clearTimeout(t);
  }, [search]);

  useEffect(() => {
    if (toast === null) return;
    const t = setTimeout(() => setToast(null), TOAST_MS);
    return () => clearTimeout(t);
  }, [toast]);

  useEffect(() => {
    void load({ ...filter, before_id: null }, false);
  }, [load, filter]);

  const days: { label: string; rows: ActivityRow[] }[] = [];
  for (const r of rows) {
    const label = dayLabel(r.at_ms, now());
    const last = days[days.length - 1];
    if (last?.label === label) last.rows.push(r);
    else days.push({ label, rows: [r] });
  }

  const toggle = (id: number) =>
    setOpen((s) => {
      const n = new Set(s);
      if (!n.delete(id)) n.add(id);
      return n;
    });

  const remove = async () => {
    setDeleting(true);
    setDeleteError(null);
    try {
      await api.deleteActivity();
      setConfirming(false);
      setToast("Activity deleted");
      await load({ ...filter, before_id: null }, false);
    } catch (e) {
      setDeleteError(errorMessage(e));
    } finally {
      setDeleting(false);
    }
  };

  const setFullText = async (on: boolean) => {
    try {
      await api.setActivityFullText(on);
      await load({ ...filter, before_id: null }, false);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const empty = view !== null && rows.length === 0;
  return (
    <section className="card" aria-labelledby="activity-h">
      <h2 id="activity-h">Activity</h2>
      <p className="dn-help">What your tools did, with who asked and who allowed it. Kept for 90 days on this computer.</p>
      <div className="row">
        <TextField
          label="Search tools and chats"
          type="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <label htmlFor="activity-who" className="dn-label">
          Who asked
        </label>
        <Select
          id="activity-who"
          value={filter.who_kind ?? "all"}
          placeholder="All"
          emptyText="None"
          groups={[
            {
              label: "Who asked",
              options: [
                { value: "all", label: "All" },
                { value: "chat", label: "Chats" },
                { value: "addon", label: "Add-ons" },
              ],
            },
          ]}
          onValueChange={(v) => setFilter({ ...filter, who_kind: v === "all" ? null : (v as "chat" | "addon") })}
        />
        <label htmlFor="activity-result" className="dn-label">
          Result
        </label>
        <Select
          id="activity-result"
          value={filter.outcome ?? "all"}
          placeholder="All"
          emptyText="None"
          groups={[
            {
              label: "Result",
              options: [
                { value: "all", label: "All" },
                { value: "done", label: "Done" },
                { value: "refused", label: "Refused" },
                { value: "failed", label: "Failed" },
              ],
            },
          ]}
          onValueChange={(v) => setFilter({ ...filter, outcome: v === "all" ? null : (v as ActivityResult) })}
        />
        <Button ref={deleteRef} variant="ghost" disabled={view === null || (rows.length === 0 && !filtered && view.unrecorded === 0)} onClick={() => setConfirming(true)}>
          Delete activity
        </Button>
      </div>
      <Switch
        label="Keep full text for sensitive tools"
        description="Off: sensitive calls keep only a fingerprint of what they were given."
        checked={view?.keep_full_text ?? false}
        disabled={view === null}
        onCheckedChange={(v) => void setFullText(v)}
      />
      {error !== null && (
        <InlineMessage tone="error" action={<Button onClick={() => void load({ ...filter, before_id: null }, false)}>Retry</Button>}>
          {error}
        </InlineMessage>
      )}
      {view !== null && view.unrecorded > 0 && (
        <InlineMessage tone="warning">
          Some activity couldn't be recorded ({view.unrecorded} {view.unrecorded === 1 ? "call" : "calls"} since Almend
          started or the list was last deleted). The tools still ran, but these calls aren't listed here.
        </InlineMessage>
      )}
      {view === null && error === null && (
        <div role="status">
          <span className="dn-visually-hidden">Loading activity…</span>
          <Skeleton /> <Skeleton /> <Skeleton />
        </div>
      )}
      {view !== null && loading && (
        <p className="dn-help" role="status">
          Loading…
        </p>
      )}
      {empty && !filtered && (
        <EmptyState title="Nothing yet">When a tool runs, it shows up here.</EmptyState>
      )}
      {empty && filtered && (
        <div>
          <p className="dn-help">No activity matches.</p>
          <Button
            variant="ghost"
            onClick={() => {
              setSearch("");
              setFilter(NO_FILTER);
            }}
          >
            Clear filters
          </Button>
        </div>
      )}
      {days.map((d) => (
        <div key={d.label}>
          <h3 className="card-subhead">{d.label}</h3>
          <ul className="link-list">
            {d.rows.map((r) => (
              <li key={r.id} className="row">
                <span className="row-title">
                  <span>{r.title}</span> <span className="dn-help">{service(r)}</span>
                </span>
                <span className="dn-help">
                  {timeLabel(r.at_ms)} · {whoLabel(r)}
                  {r.approval !== null && ` · ${APPROVED_BY[r.approval]}`}
                </span>
                <Badge tone={RESULT[r.outcome].tone}>{RESULT[r.outcome].label}</Badge>
                {r.reason !== null && <span className="dn-help">{r.reason}</span>}
                {r.arguments !== null && !open.has(r.id) && <span className="dn-help">{preview(r.arguments)}</span>}
                <Button variant="ghost" aria-expanded={open.has(r.id)} onClick={() => toggle(r.id)}>
                  {open.has(r.id) ? "Hide" : "Show"}
                  <span className="dn-visually-hidden"> what {r.title} was given</span>
                </Button>
                {open.has(r.id) &&
                  (r.arguments !== null ? (
                    <pre className="tool-args">{r.arguments}</pre>
                  ) : r.fingerprint !== null ? (
                    <p className="dn-help">Sensitive · fingerprint {r.fingerprint}. The full text isn't kept.</p>
                  ) : (
                    <p className="dn-help">No arguments are kept for this call.</p>
                  ))}
              </li>
            ))}
          </ul>
        </div>
      ))}
      {view?.more === true && rows.length > 0 && (
        <Button disabled={loading} onClick={() => void load({ ...filter, before_id: rows[rows.length - 1]!.id }, true)}>Show more</Button>
      )}
      {toast !== null && (
        <p className="dn-help" role="status">
          {toast}
        </p>
      )}
      <ConfirmDialog
        open={confirming}
        onOpenChange={(o) => {
          if (!deleting) setConfirming(o);
        }}
        title="Delete all activity?"
        confirmLabel="Delete activity"
        busy={deleting}
        error={deleteError}
        onConfirm={() => void remove()}
        returnFocusTo={deleteRef}
      >
        This removes the record of what your tools did on this computer. It doesn't undo anything the tools did.
      </ConfirmDialog>
    </section>
  );
}
