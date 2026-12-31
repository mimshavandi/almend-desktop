import { ChevronDown, ChevronUp, Copy } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type ActivityApproval,
  type ActivityFilter,
  type ActivityResult,
  type ActivityRow,
  type ActivityView,
  type NodeActivityStatus,
} from "../ipc/types";
import { notInThisBuild } from "../buildFeatures";
import { ConfirmDialog } from "./ConfirmDialog";
import { Badge, Button, EmptyState, InlineMessage, SearchField, Select, Skeleton, Switch } from "./primitives";

const APPROVED_BY: Record<ActivityApproval, string> = {
  read: "Not asked (read)",
  always: "Always allowed",
  this_call: "You (this call)",
  chat_grant: "You (allowed for this chat)",
  held: "A held answer",
  after_read: "You (asked first: the chat had read outside content)",
};

const RESULT: Record<ActivityResult, { label: string; tone: "success" | "warning" | "danger" | "neutral" }> = {
  done: { label: "Done", tone: "success" },
  refused: { label: "Refused", tone: "warning" },
  failed: { label: "Failed", tone: "danger" },
  not_done: { label: "Not done", tone: "neutral" },
  waiting: { label: "Needs your answer", tone: "warning" },
};

const NO_FILTER: ActivityFilter = { who_kind: null, outcome: null, text: null, before_id: null };

const INCOGNITO_NOTE = "Incognito · removed when you leave the chat";

/** What the Node sent is isolated (<bdi>), so a right-to-left override in it can't reorder our words. */
function B({ children }: { children: ReactNode }) {
  return <bdi>{children}</bdi>;
}

function whoLabel(r: ActivityRow, node: string | null): ReactNode {
  if (r.who.kind === "addon") {
    const fromNode = r.source !== "local";
    return (
      <>
        {fromNode ? "Node" : "Add-on"}
        {fromNode && node !== null && (
          <>
            {" · "}
            <B>{node}</B>
          </>
        )}
        {" · "}
        <B>{r.who.name}</B>
        {r.who.job !== null && (
          <>
            {" · "}
            <B>{r.who.job}</B>
          </>
        )}
      </>
    );
  }
  if (r.incognito) return INCOGNITO_NOTE;
  return r.chat_title === null ? "Chat" : `Chat · ${r.chat_title}`;
}

function approvedBy(r: ActivityRow & { approval: ActivityApproval }): ReactNode {
  return r.approval === "held" && r.via_device !== null ? (
    <>
      A held answer from <B>{r.via_device}</B>
    </>
  ) : (
    APPROVED_BY[r.approval]
  );
}

function ago(ms: number, nowMs: number): string {
  const min = Math.max(0, Math.floor((nowMs - ms) / 60_000));
  if (min < 1) return "just now";
  const unit = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"} ago`;
  if (min < 60) return unit(min, "minute");
  if (min < 24 * 60) return unit(Math.floor(min / 60), "hour");
  return unit(Math.floor(min / (24 * 60)), "day");
}

/** Problems a wait won't clear (the Node's clock or version, a database that refuses). */
const LASTING = new Set(["node_refused", "node_version", "activity"]);

function service(r: ActivityRow): string {
  return r.server_id === "built-in" ? "Almend" : r.server_id.replace(/^plugin:/, "");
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

type Density = "compact" | "comfortable";
const DENSITY_KEY = "dn.activityDensity";

function readDensity(): Density {
  try {
    return localStorage.getItem(DENSITY_KEY) === "comfortable" ? "comfortable" : "compact";
  } catch {
    return "compact";
  }
}

const TEXT_LINES = 8;
const TEXT_CHARS = 700;

/** An input shown as text in a capped block, with Copy and, for a long one, Show all. */
function TextBlock({ title, text, onCopied, onCopyFailed }: { title: string; text: string; onCopied: () => void; onCopyFailed: () => void }) {
  const [all, setAll] = useState(false);
  const long = text.length > TEXT_CHARS || text.split("\n").length > TEXT_LINES;
  const copy = () => {
    if (navigator.clipboard === undefined) onCopyFailed();
    else void navigator.clipboard.writeText(text).then(onCopied, onCopyFailed);
  };
  return (
    <div className="blk">
      <div className="blk-h">
        <span>{title}</span>
        <Button variant="ghost" size="sm" aria-label={`Copy ${title.toLowerCase()}`} onClick={copy}>
          <Copy size={14} aria-hidden="true" /> Copy
        </Button>
      </div>
      <pre
        className={`tool-args${long && !all ? " cut" : ""}${all ? " all" : ""}`}
        {...(all ? { tabIndex: 0, role: "region", "aria-label": `${title}, full text` } : {})}
      >
        {text}
      </pre>
      {long && !all && (
        <div className="all">
          <Button variant="ghost" size="sm" onClick={() => setAll(true)}>
            Show all ({text.length < 1024 ? `${text.length} characters` : `${(text.length / 1024).toFixed(1)} KB`})
          </Button>
        </div>
      )}
    </div>
  );
}

const SEARCH_DELAY_MS = 250;
const TOAST_MS = 4000;
const NODE_POLL_MS = 30_000;

/**
 * Settings › Activity (#897, #1687): a read-only list of what tools did, who asked and who allowed it. Kept 90 days on this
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
  const [density, setDensity] = useState<Density>(readDensity);
  const [node, setNode] = useState<NodeActivityStatus | null>(null);
  const [retrying, setRetrying] = useState(false);
  const copied = useRef<number | null>(null);
  // Rows being answered (true) or whose answer didn't save (false), by row id.
  const [answering, setAnswering] = useState<Map<number, boolean>>(new Map());
  const [announce, setAnnounce] = useState("");
  const showButtons = useRef(new Map<number, HTMLButtonElement>());
  const firstWaiting = useRef<HTMLLIElement | null>(null);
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

  // Saves the person's answer, or takes it back (`happened` null). Nothing is run by it.
  const settle = async (r: ActivityRow, happened: boolean | null) => {
    if (r.settle_key === null) return;
    setAnswering((m) => new Map(m).set(r.id, true));
    try {
      if (happened === null) await api.reopenUnknownOutcome(r.settle_key);
      else await api.resolveUnknownOutcome(r.settle_key, happened);
      setAnswering((m) => {
        const n = new Map(m);
        n.delete(r.id);
        return n;
      });
      await load({ ...filterRef.current, before_id: null }, false);
      setAnnounce(happened === null ? "Answer taken back" : happened ? "Marked as done" : "Marked as not done");
      showButtons.current.get(r.id)?.focus();
    } catch {
      setAnswering((m) => new Map(m).set(r.id, false));
    }
  };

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

  // What is known about the paired Node's rows; new rows that came across show in the list.
  const filterRef = useRef(filter);
  filterRef.current = filter;
  const takeNode = useCallback(
    (s: NodeActivityStatus) => {
      setNode(s);
      if (copied.current !== null && s.last_copied_ms !== copied.current) {
        void load({ ...filterRef.current, before_id: null }, false);
      }
      copied.current = s.last_copied_ms;
    },
    [load],
  );
  useEffect(() => {
    let live = true;
    const ask = () =>
      api.nodeActivityStatus().then(
        (s) => live && takeNode(s),
        (e) => {
          // A build without the paid features has no Node: nothing to show, nothing to ask again.
          if (notInThisBuild(e)) clearInterval(t);
          else if (live) setError(errorMessage(e));
        },
      );
    const t = setInterval(() => void ask(), NODE_POLL_MS);
    void ask();
    return () => {
      live = false;
      clearInterval(t);
    };
  }, [api, takeNode]);

  const retry = async () => {
    setRetrying(true);
    try {
      takeNode(await api.retryNodeActivity());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setRetrying(false);
    }
  };

  const days: { label: string; rows: ActivityRow[] }[] = [];
  for (const r of rows) {
    const label = dayLabel(r.at_ms, now());
    const last = days[days.length - 1];
    if (last?.label === label) last.rows.push(r);
    else days.push({ label, rows: [r] });
  }

  const chooseDensity = (d: Density) => {
    setDensity(d);
    try {
      localStorage.setItem(DENSITY_KEY, d);
    } catch {
      // A convenience only.
    }
  };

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
      try {
        takeNode(await api.nodeActivityStatus());
      } catch (e) {
        if (!notInThisBuild(e)) setError(errorMessage(e));
      }
    } catch (e) {
      setDeleteError(errorMessage(e));
    } finally {
      setDeleting(false);
    }
  };

  const [exporting, setExporting] = useState(false);
  // The whole log goes to a file the person places; only the filters apply.
  const exportLog = async () => {
    setExporting(true);
    try {
      const path = await api.exportActivity({ ...filter, before_id: null });
      if (path !== null) setToast("Activity log exported");
    } catch (e) {
      setError(`Couldn't export. ${errorMessage(e)}`);
    } finally {
      setExporting(false);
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
  const count = (o: ActivityResult) => view?.summary.by_result.find((r) => r.outcome === o)?.count ?? 0;
  const topTools = view?.summary.by_tool.slice(0, 5) ?? [];
  const topMax = Math.max(1, ...topTools.map((x) => x.count));
  const compact = density === "compact";

  const question = (r: ActivityRow) =>
    r.outcome === "waiting" &&
    r.settle_key !== null && (
      <div className="cr-question" role="group" aria-label={`Did ${r.title} happen?`}>
        <span>Did {r.title} happen?</span>{" "}
        <Button variant="secondary" disabled={answering.get(r.id) === true} onClick={() => void settle(r, true)}>
          Yes, it happened
          <span className="dn-visually-hidden">: {r.title} happened</span>
        </Button>{" "}
        <Button variant="secondary" disabled={answering.get(r.id) === true} onClick={() => void settle(r, false)}>
          No, it didn't
          <span className="dn-visually-hidden">: {r.title} didn't happen</span>
        </Button>
        <span className="dn-help"> Almend won't run it again by itself.</span>
        {answering.get(r.id) === false && <InlineMessage tone="error">Couldn't save your answer. Try again.</InlineMessage>}
      </div>
    );

  const notes = (r: ActivityRow) => (
    <>
      {r.confirmed && <span className="dn-help">you confirmed</span>}
      {r.outcome === "waiting" && (
        <span className="dn-help">
          Almend closed, or lost the connection, before {service(r)} answered, so it isn't known whether this happened.
        </span>
      )}
      {r.reason !== null && r.outcome !== "waiting" && <span className="dn-help">{r.reason}</span>}
      {r.confirmed && r.answered_at_ms !== null && (
        <span className="dn-help">
          {r.outcome === "done"
            ? `You said this happened, ${timeLabel(r.answered_at_ms)}.`
            : `You said this didn't happen, ${timeLabel(r.answered_at_ms)}. Almend hasn't run it again.`}
        </span>
      )}
      {r.confirmed && r.settle_key !== null && (
        <Button variant="ghost" disabled={answering.get(r.id) === true} onClick={() => void settle(r, null)}>
          Change answer
          <span className="dn-visually-hidden"> for {r.title}</span>
        </Button>
      )}
    </>
  );

  const detail = (r: ActivityRow) => (
    <div className="cx" id={`cr-detail-${r.id}`}>
      <dl className="cx-meta">
        <div>
          <dt>When</dt>
          <dd>
            {dayLabel(r.at_ms, now())} {timeLabel(r.at_ms)}
          </dd>
        </div>
        <div>
          <dt>Asked by</dt>
          <dd>{whoLabel(r, node?.name ?? null)}</dd>
        </div>
        <div>
          <dt>Allowed by</dt>
          <dd>{r.approval !== null ? approvedBy({ ...r, approval: r.approval }) : "Not recorded"}</dd>
        </div>
        <div>
          <dt>Service</dt>
          <dd>{service(r)}</dd>
        </div>
      </dl>
      {r.arguments !== null ? (
        <TextBlock title="Input" text={r.arguments} onCopied={() => setToast("Copied")} onCopyFailed={() => setToast("Couldn't copy")} />
      ) : r.fingerprint !== null ? (
        <div className="fp">
          <span>
            The text isn't kept, because this tool is marked sensitive and “Keep full text” is off. Almend kept a fingerprint
            of what it was given.
          </span>
          <span>
            Fingerprint <code>{r.fingerprint}</code>
          </span>
        </div>
      ) : (
        <p className="dn-help">No arguments are kept for this call.</p>
      )}
      {r.output !== null ? (
        <TextBlock title="Output" text={r.output} onCopied={() => setToast("Copied")} onCopyFailed={() => setToast("Couldn't copy")} />
      ) : r.output_fingerprint !== null ? (
        <div className="fp">
          <span>
            {view?.keep_full_text === true
              ? "Not kept: “Keep full text” was off when this ran. Almend kept a fingerprint of what the tool returned."
              : "Not kept: the output isn't saved while “Keep full text” is off. Almend kept a fingerprint of what the tool returned."}
          </span>
          <span>
            Fingerprint <code>{r.output_fingerprint}</code>
          </span>
        </div>
      ) : (
        <p className="dn-help">Output: not kept.</p>
      )}
    </div>
  );

  const callRow = (r: ActivityRow) => {
    const isOpen = open.has(r.id);
    return (
      <li
        key={r.id}
        className={`cr${isOpen ? " open" : ""}`}
        ref={r.outcome === "waiting" && r === rows.find((x) => x.outcome === "waiting") ? firstWaiting : undefined}
      >
        <div className="cr-line">
          <span className="cr-name">
            <b>{r.title}</b>
            <span>
              {service(r)}
              {compact && r.incognito && (
                <>
                  {" · "}
                  {INCOGNITO_NOTE}
                </>
              )}
              {compact && !r.incognito && r.chat_title !== null && (
                <>
                  {" · "}
                  <B>{r.chat_title}</B>
                </>
              )}
            </span>
          </span>
          <span className="cr-time">{timeLabel(r.at_ms)}</span>
          <span className="cr-pill">
            <Badge tone={RESULT[r.outcome].tone}>{RESULT[r.outcome].label}</Badge>
          </span>
          <Button
            variant="ghost"
            className="cr-chev"
            aria-expanded={isOpen}
            aria-controls={isOpen ? `cr-detail-${r.id}` : undefined}
            ref={(el) => {
              if (el === null) showButtons.current.delete(r.id);
              else showButtons.current.set(r.id, el);
            }}
            onClick={() => toggle(r.id)}
          >
            {isOpen ? <ChevronUp size={16} aria-hidden="true" /> : <ChevronDown size={16} aria-hidden="true" />}
            <span className="dn-visually-hidden">What {r.title} was given</span>
          </Button>
        </div>
        {!compact && (
          <p className="dn-help cr-meta">
            {whoLabel(r, node?.name ?? null)}
            {r.approval !== null && <> · {approvedBy({ ...r, approval: r.approval })}</>}
          </p>
        )}
        <div className="cr-notes">{notes(r)}</div>
        {question(r)}
        {isOpen && detail(r)}
      </li>
    );
  };

  return (
    <>
      <div className="act-head">
        <p className="dn-help">
          What your tools did, with who asked and who allowed it. Kept for 90 days on this computer. The whole log is in the
          file you export.
        </p>
        <div className="row-actions">
          <Button
            variant="secondary"
            loading={exporting}
            disabled={view === null || view.summary.total === 0 || exporting}
            onClick={() => void exportLog()}
          >
            Export activity log
          </Button>
          <Button
            ref={deleteRef}
            variant="secondary"
            disabled={view === null || (rows.length === 0 && !filtered && view.unrecorded === 0)}
            onClick={() => setConfirming(true)}
          >
            Delete activity
          </Button>
        </div>
      </div>

      <div className="keeps">
        <Switch
          label="Keep full text"
          description={
            view?.keep_full_text === true
              ? "On: sensitive calls keep their full text, and every call's result is saved (up to 64 KB each), for 90 days, on this computer only. Turning it off removes the saved results; fingerprints stay."
              : "Off: sensitive calls keep only a fingerprint of what they were given, and no results are saved."
          }
          checked={view?.keep_full_text ?? false}
          disabled={view === null}
          onCheckedChange={(v) => void setFullText(v)}
        />
      </div>

      {node?.paired === true && <NodeNotice node={node} now={now().getTime()} retrying={retrying} onRetry={() => void retry()} />}
      {error !== null && (
        <InlineMessage tone="error" action={<Button onClick={() => void load({ ...filter, before_id: null }, false)}>Retry</Button>}>
          {error}
        </InlineMessage>
      )}
      {view !== null && view.waiting > 0 && filter.outcome !== "waiting" && (
        <InlineMessage
          tone="warning"
          action={
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                setSearch("");
                setFilter({ ...NO_FILTER, outcome: "waiting" });
                window.setTimeout(() => (firstWaiting.current?.querySelector<HTMLElement>(".cr-question button") ?? firstWaiting.current?.querySelector<HTMLElement>("button"))?.focus(), 300);
              }}
            >
              Show them
            </Button>
          }
        >
          {view.waiting} {view.waiting === 1 ? "call needs" : "calls need"} your answer: Almend doesn't know whether{" "}
          {view.waiting === 1 ? "it" : "they"} happened.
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

      {view !== null && view.summary.total > 0 && (
        <>
          <ul className="stats" data-testid="activity-summary" aria-label="Totals">
            <li className="stat">
              <b>{view.summary.total}</b>
              <span>{filtered ? (view.summary.total === 1 ? "Call matches" : "Calls match") : "Calls in 90 days"}</span>
            </li>
            <li className="stat">
              <b>{count("done")}</b>
              <span>Done</span>
            </li>
            {count("failed") > 0 && (
              <li className="stat bad">
                <b>{count("failed")}</b>
                <span>Failed</span>
              </li>
            )}
            {count("waiting") > 0 && (
              <li className="stat warn">
                <b>{count("waiting")}</b>
                <span>Needs your answer</span>
              </li>
            )}
          </ul>
          <section className="card" aria-labelledby="activity-top-h">
            <h2 id="activity-top-h">Most used</h2>
            <div className="tools-top">
              {topTools.map((x) => (
                <div className="tool-line" key={`${x.server_id}\u0000${x.title}`}>
                  <span>{x.title}</span>
                  <span className="meter" aria-hidden="true">
                    <i style={{ width: `${Math.round((x.count / topMax) * 100)}%` }} />
                  </span>
                  <span className="n">{x.count}</span>
                </div>
              ))}
            </div>
          </section>
        </>
      )}

      {empty && !filtered && (
        <section className="card">
          <EmptyState title="Nothing yet">
            Each time a chat or an add-on uses a tool, it shows up here: tool servers you've connected, and Almend's own tools
            for artifacts, charts, data files and searching your chats.
          </EmptyState>
        </section>
      )}

      {view !== null && !(empty && !filtered) && (
        <section className="card" aria-labelledby="activity-latest-h">
          <div className="lc-head">
            <h2 id="activity-latest-h">Latest calls</h2>
            <div className="seg" role="group" aria-label="Density">
              {(["compact", "comfortable"] as const).map((d) => (
                <button key={d} type="button" aria-pressed={density === d} onClick={() => chooseDensity(d)}>
                  {d === "compact" ? "Compact" : "Comfortable"}
                </button>
              ))}
            </div>
          </div>
          <div className="filter-bar act">
            <SearchField wide label="Search tools and chats" value={search} onChange={(e) => setSearch(e.target.value)} />
            <div className="dn-field">
              <label htmlFor="activity-who">Who asked</label>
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
                      { value: "node", label: "Node" },
                    ],
                  },
                ]}
                onValueChange={(v) => setFilter({ ...filter, who_kind: v === "all" ? null : (v as "chat" | "addon" | "node") })}
              />
            </div>
            <div className="dn-field">
              <label htmlFor="activity-result">Result</label>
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
                      { value: "not_done", label: "Not done" },
                      { value: "waiting", label: "Needs your answer" },
                    ],
                  },
                ]}
                onValueChange={(v) => setFilter({ ...filter, outcome: v === "all" ? null : (v as ActivityResult) })}
              />
            </div>
          </div>
          {loading && (
            <p className="dn-help" role="status">
              Loading…
            </p>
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
              <ul className="cr-list">{d.rows.map(callRow)}</ul>
            </div>
          ))}
          {view?.more === true && rows.length > 0 && (
            <div className="more">
              <Button
                variant="ghost"
                disabled={loading}
                onClick={() => void load({ ...filter, before_id: rows[rows.length - 1]!.id }, true)}
              >
                Show more
              </Button>
            </div>
          )}
        </section>
      )}

      <p className="dn-visually-hidden" role="status">
        {announce}
      </p>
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
        <p>This removes the record of what your tools did on this computer. It doesn't undo anything the tools did.</p>
        {view !== null && view.waiting > 0 && (
          <p>
            {view.waiting === 1
              ? "1 call still needs your answer; deleting it means it stays unknown whether it happened."
              : `${view.waiting} calls still need your answer; deleting them means it stays unknown whether they happened.`}
          </p>
        )}
        {node?.paired === true && (
          <>
            <p>
              A paired Node keeps its own entries; Delete activity asks it to drop them too. If it can't be reached, they
              are dropped the next time it is.
            </p>
            <p>If you unpair the Node before then, it keeps its entries until you delete them on it.</p>
            <p>A Node you pair later is also asked to drop its entries from before this Delete.</p>
          </>
        )}
      </ConfirmDialog>
    </>
  );
}

/**
 * What is known about the paired Node's rows (#999): a quiet line when it is reachable; a
 * warning with Retry when it isn't (it is tried again by itself) or refused (it won't clear
 * by itself); and one more warning while a Delete hasn't reached it.
 */
function NodeNotice({
  node,
  now,
  retrying,
  onRetry,
}: {
  node: NodeActivityStatus;
  now: number;
  retrying: boolean;
  onRetry: () => void;
}) {
  const name = node.name === null ? <>Your Node</> : <B>{node.name}</B>;
  const retryButton = (
    <Button variant="ghost" size="sm" loading={retrying} disabled={retrying} onClick={onRetry}>
      Retry
    </Button>
  );
  const last = node.last_copied_ms === null ? null : ago(node.last_copied_ms, now);
  const p = node.problem;
  return (
    <>
      {p === null && (
        <p className="dn-help" role="status">
          {name}: {last === null ? "nothing copied yet." : `copied ${last}.`}
        </p>
      )}
      {p !== null && !LASTING.has(p.code) && (
        <InlineMessage tone="warning" action={retryButton}>
          {name} isn't reachable, so its latest activity isn't shown{last === null ? "" : ` (last copied ${last})`}. We keep
          trying.
        </InlineMessage>
      )}
      {p !== null && LASTING.has(p.code) && (
        <InlineMessage tone="warning" action={retryButton}>
          {p.code === "node_version" ? <>{name} is too old to share its activity. Update it.</> : <B>{p.message}</B>}
        </InlineMessage>
      )}
      {node.delete_pending && (
        <InlineMessage tone="warning">
          Your Delete hasn't reached {name} yet. It will when the Node is back.
        </InlineMessage>
      )}
    </>
  );
}
