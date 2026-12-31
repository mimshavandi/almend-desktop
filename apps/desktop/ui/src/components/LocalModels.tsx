// "On this device" card (T-SHELL-07): curated catalogue models with download state and
// fit status. Download row states follow design-system §4: queued, downloading (progress
// bar with size + ETA, Pause), paused, verifying, ready, failed (reason + Retry). Licence and
// model card are shown before download, with a warning for missing / non-commercial /
// custom licences (any licence is allowed).

import { Copy, Cpu, Download, Pause, Play, Plus, RotateCcw, ThumbsUp, Trash2, TriangleAlert, Undo2, X } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type HiddenLocalModel, type AddModelLink, type DenylistStatus, type FitStatus, type LocalCompute, type LocalModelRow } from "../ipc/types";
import { cachedName, uploadLine } from "../models";
import { compareSentence, fileDetails, idPart, plainLabels, type FileCopy } from "../modelFiles";
import { FileTip } from "./FileTip";
import { NotOnListBadge, notOnListNote } from "./NotOnList";
import { Badge, Button, ICON, IconButton, InlineMessage } from "./primitives";
import { useToast } from "./toast";
import { AddFromHub } from "./AddFromHub";
import { CacheModelDialog } from "./CacheModelDialog";
import { ConfirmDialog } from "./ConfirmDialog";
import { Dialog } from "./Dialog";
import { ModelCheck } from "./ModelCheck";
import { onHubDownloadFinished, pauseHubDownload, startHubDownload, useHubDownloads } from "../hubDownloads";

export const SMALL = { size: 12, strokeWidth: 1.5 } as const;

/** How long Undo stays on the toast after Remove (#176); the app deletes the file a little later. */
export const REMOVE_UNDO_MS = 10_000;

/** `2026-12-03` as "3 Dec 2026" (fixed, not the device's locale, so the line reads the same everywhere). */
function day(iso: string | null): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso ?? "");
  if (m === null) return iso ?? "";
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  return `${Number(m[3])} ${months[Number(m[2]) - 1] ?? m[2]} ${m[1]}`;
}

/** One of the models we recommend, from the catalogue's flag (#219). */
export function RecommendedBadge() {
  return (
    <Badge tone="neutral" icon={<ThumbsUp {...SMALL} aria-hidden="true" />}>
      Recommended
    </Badge>
  );
}

export function formatBytes(b: number): string {
  if (b >= 1e9) return `${(b / 1e9).toFixed(1)} GB`;
  if (b >= 1e6) return `${Math.round(b / 1e6)} MB`;
  return `${Math.max(1, Math.round(b / 1e3))} KB`;
}

export function formatEta(remaining: number, bytesPerSec: number): string | null {
  if (bytesPerSec <= 0) return null;
  const s = Math.round(remaining / bytesPerSec);
  if (s < 60) return "less than a minute left";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min left`;
  return `${Math.floor(m / 60)} h ${m % 60} min left`;
}

export const FIT: Record<FitStatus, { label: string; tone: "success" | "warning" | "danger" }> = {
  ready: { label: "Fits", tone: "success" },
  caution: { label: "Tight fit", tone: "warning" },
  memory_pressure: { label: "Memory pressure", tone: "warning" },
  memory_blocked: { label: "Won't fit", tone: "danger" },
};

const FIT_RANK: Record<FitStatus, number> = { ready: 0, caution: 1, memory_pressure: 1, memory_blocked: 2 };

/** The list, best fit first (#1049): the models recommended for this computer, then the others
 * that fit, then those that fit with limits, then those that won't fit; the largest first in
 * each step; equal sizes keep their order. A model that won't fit is last even when it carries
 * the Recommended chip. An estimated fit (a model not downloaded yet) ranks like a measured one. Files found in the Hugging Face cache come last, in the order they arrived: the
 * person put them there, so they are not ranked. Plain code over the fit result and the size. */
export function bestFitFirst(rows: LocalModelRow[]): LocalModelRow[] {
  const key = (r: LocalModelRow): [number, number, number] =>
    r.origin === "hf_cache" && !r.on_list
      ? [3, 0, 0]
      : [r.fit.status === "memory_blocked" ? 2 : r.recommended === true ? 0 : 1, FIT_RANK[r.fit.status], -r.size];
  return [...rows].sort((a, b) => {
    const [x, y] = [key(a), key(b)];
    return x[0] - y[0] || x[1] - y[1] || x[2] - y[2];
  });
}

/** Why a model fits or not. The "Fits" badge already says it fits, so that sentence is read to a
 * screen reader only; every other status shows its sentence (#1049). */
export function FitReason({ status, reason }: { status: FitStatus; reason: string }) {
  return <span className={status === "ready" ? "dn-visually-hidden" : "dn-help"}>{reason}</span>;
}

export function LocalModelsCard({
  api,
  initial,
  onReady,
  link = null,
  onLinkClosed,
  compute = null,
}: {
  api: Api;
  initial: LocalModelRow[];
  /** Where local models run; on the processor it is shown as a notice, not hidden. */
  compute?: LocalCompute | null;
  /** A model finished downloading: refresh pickers and the composer state. */
  onReady: () => void;
  /** An almend:// link to confirm (opens the add panel on it). */
  link?: AddModelLink | null;
  onLinkClosed?: () => void;
}) {
  const [rows, setRows] = useState<LocalModelRow[]>(initial);
  const copies = fileCopies(rows);
  const [adding, setAdding] = useState(false);
  const addRef = useRef<HTMLButtonElement>(null);
  const [announce, setAnnounce] = useState("");
  // Following downloads failed: say so (with Retry) rather than show frozen rows (#141).
  const [watchError, setWatchError] = useState<string | null>(null);
  const [watchTry, setWatchTry] = useState(0);
  // Rows updated by events before the snapshot arrived: the snapshot must not undo them.
  const fresh = useRef<Set<string>>(new Set());
  const prev = useRef<Map<string, string>>(new Map(initial.map((r) => [r.id, r.state.state])));
  const wasRemoving = useRef<Set<string>>(new Set(initial.filter((r) => r.removing === true).map((r) => r.id)));

  // Cache models the person stopped using (#1965), with "Use again". Read again when the list
  // changes: stopping one removes its row.
  const [hidden, setHidden] = useState<HiddenLocalModel[]>([]);
  const [hiddenError, setHiddenError] = useState<string | null>(null);
  const [hiddenTry, setHiddenTry] = useState(0);
  useEffect(() => {
    let alive = true;
    api
      .listHiddenLocalModels()
      .then((h) => {
        if (!alive) return;
        setHidden(h);
        setHiddenError(null);
      })
      .catch((e: unknown) => alive && setHiddenError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api, rows.length, hiddenTry]);
  const useAgain = (m: HiddenLocalModel) =>
    api
      .useLocalModelAgain(m.key)
      .then(() => {
        setHiddenTry((n) => n + 1);
        onReady();
        toast({ tone: "success", title: `${m.name} is used again` });
      })
      .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));

  // Almend's list of blocked models (#1248): say when this build can't block, or its list is old.
  const [list, setList] = useState<DenylistStatus | null>(null);
  const [listError, setListError] = useState(false);
  useEffect(() => {
    let alive = true;
    api
      .denylistStatus()
      .then((s) => alive && setList(s))
      .catch(() => alive && setListError(true));
    return () => {
      alive = false;
    };
  }, [api]);

  useEffect(() => {
    let alive = true;
    setWatchError(null);
    void api
      .watchLocalModels((ev) => {
        if (!alive) return;
        if (ev.type === "removed") {
          setRows((list) => list.filter((r) => r.id !== ev.id));
          prev.current.delete(ev.id);
          return;
        }
        fresh.current.add(ev.row.id);
        // Upsert: Hub downloads and cache models arrive as new rows.
        setRows((list) => (list.some((r) => r.id === ev.row.id) ? list.map((r) => (r.id === ev.row.id ? ev.row : r)) : [...list, ev.row]));
        const was = prev.current.get(ev.row.id);
        prev.current.set(ev.row.id, ev.row.state.state);
        const removing = ev.row.removing === true;
        // A removal ended (deleted, undone or failed): the pickers may have changed.
        if (wasRemoving.current.has(ev.row.id) && !removing) onReady();
        if (removing) wasRemoving.current.add(ev.row.id);
        else wasRemoving.current.delete(ev.row.id);
        if (ev.row.state.state === "ready" && was !== "ready") {
          onReady();
          // Polite, once per finished download (design-system §7).
          setAnnounce("");
          window.setTimeout(() => setAnnounce(`${ev.row.name} downloaded`), 50);
        }
      })
      .then((list) => {
        if (!alive) return;
        setRows((current) =>
          list.map((r) => (fresh.current.has(r.id) ? (current.find((c) => c.id === r.id) ?? r) : r)),
        );
        for (const r of list) if (!fresh.current.has(r.id)) prev.current.set(r.id, r.state.state);
      })
      .catch((e: unknown) => {
        if (alive) setWatchError(errorMessage(e));
      });
    return () => {
      alive = false;
    };
  }, [api, onReady, watchTry]);

  // Hugging Face downloads started from the dialog. They run outside this list (hubDownloads),
  // so they keep going, and show here again, after Settings is closed and opened.
  const hub = useHubDownloads();
  const toast = useToast();
  useEffect(
    () =>
      onHubDownloadFinished((d) => {
        // The app shows the toast and refreshes the catalogue (also with Settings closed).
        setAnnounce("");
        window.setTimeout(() => setAnnounce(`${d.label} downloaded`), 50);
        // The new model's row comes with the next snapshot.
        setWatchTry((n) => n + 1);
      }),
    [],
  );
  // The search model is missing: say so at the top, with Download (#1966).
  const missingSearch = rows.find(
    (r) => r.built_in === true && (r.state.state === "not_downloaded" || r.state.state === "failed") && r.removing !== true,
  );
  // One click starts one download: the button waits until the app answers.
  const [startingSearch, setStartingSearch] = useState(false);
  const downloadSearch = () => {
    if (missingSearch === undefined || startingSearch) return;
    setStartingSearch(true);
    api
      .downloadModel(missingSearch.id)
      .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }))
      .finally(() => setStartingSearch(false));
  };
  const runHub = (d: Parameters<typeof startHubDownload>[1], from = 0) => startHubDownload(api, d, from);
  const closeDialog = () => {
    setAdding(false);
    if (link !== null) onLinkClosed?.();
  };

  return (
    <section className="card" aria-labelledby="local-h">
      <div className="card-head">
        <h2 id="local-h">On this device</h2>
        <Button ref={addRef} size="sm" variant="primary" icon={<Plus {...ICON} aria-hidden="true" />} onClick={() => setAdding(true)}>
          Add a model
        </Button>
      </div>
      <p className="dn-help">
        Runs on this computer; nothing leaves it. Downloads resume if interrupted and are checked
        against their published checksum.
      </p>
      {listError && <InlineMessage tone="warning">Couldn't read Almend's list of blocked models.</InlineMessage>}
      {list?.state === "no_key" && (
        <InlineMessage tone="info">This version of Almend doesn't block any models yet.</InlineMessage>
      )}
      {list?.state === "invalid" && (
        <InlineMessage tone="error">
          Almend's list of blocked models can't be read, so no model is blocked. {list.message}
        </InlineMessage>
      )}
      {list?.state === "active" && list.stale && (
        <InlineMessage tone="warning">
          This version of Almend has a list of blocked models from {day(list.issued)}. Update Almend to get the latest.
        </InlineMessage>
      )}
      {compute !== null &&
        (compute.mode === "cpu" ? (
          <div data-testid="local-compute" data-mode="cpu">
            <InlineMessage tone="info">{compute.description}</InlineMessage>
          </div>
        ) : (
          <p className="dn-help local-compute" data-testid="local-compute" data-mode={compute.mode}>
            <Cpu {...SMALL} aria-hidden="true" /> {compute.description}
          </p>
        ))}
      <Dialog
        open={adding || link !== null}
        onOpenChange={(o) => {
          if (!o) closeDialog();
        }}
        title="Add a model"
        description="From Hugging Face. Nothing downloads until you choose a version."
        returnFocusTo={addRef}
        testId="add-model-dialog"
      >
        <AddFromHub
          api={api}
          {...(link !== null ? { link } : {})}
          compute={compute}
          onClose={closeDialog}
          isDownloading={(key) => hub[key]?.kind === "running"}
          onDownload={(d) => {
            closeDialog();
            runHub(d);
          }}
        />
      </Dialog>
      {Object.entries(hub).map(([key, h]) => (
        <div key={key} className="row" data-testid="hub-download">
          <div className="row-main">
            <span className="row-title" id={`hubdl-${key}`}>
              {h.d.label}
            </span>
            <span className="dn-help local-origin">From Hugging Face</span>
            {h.kind === "failed" && <InlineMessage tone="error">{h.error}</InlineMessage>}
          </div>
          {h.kind === "failed" && (
            <div className="row-actions local-actions">
              <Button
                size="sm"
                icon={<RotateCcw {...ICON} aria-hidden="true" />}
                aria-describedby={`hubdl-${key}`}
                onClick={() => runHub(h.d, 0)}
              >
                Retry
              </Button>
            </div>
          )}
          {h.kind !== "failed" && (
            <div className="dl-strip">
              <div
                className="dl-bar"
                role="progressbar"
                aria-labelledby={`hubdl-${key}`}
                aria-valuemin={0}
                aria-valuemax={h.total}
                aria-valuenow={h.done}
                aria-valuetext={`${formatBytes(h.done)} of ${formatBytes(h.total)}`}
              >
                <span style={{ width: `${h.total > 0 ? Math.min(100, (h.done / h.total) * 100) : 0}%` }} />
              </div>
              <span className="dn-help dl-text">
                {h.kind === "paused" ? "Paused at " : ""}
                {formatBytes(h.done)} of {formatBytes(h.total)}
              </span>
              <span className="dl-controls">
                {h.kind === "running" ? (
                  <IconButton
                    size="sm"
                    label="Pause download"
                    aria-label={`Pause download of ${h.d.label}`}
                    onClick={() =>
                      void pauseHubDownload(api, h.d).catch((e: unknown) =>
                        toast({ tone: "error", title: `Couldn't pause the download. ${errorMessage(e)}` }),
                      )
                    }
                  >
                    <Pause {...ICON} aria-hidden="true" />
                  </IconButton>
                ) : (
                  <IconButton
                    size="sm"
                    label="Resume download"
                    aria-label={`Resume download of ${h.d.label}`}
                    onClick={() => runHub(h.d, h.done)}
                  >
                    <Play {...ICON} aria-hidden="true" />
                  </IconButton>
                )}
              </span>
            </div>
          )}
        </div>
      ))}
      {watchError !== null && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => setWatchTry((n) => n + 1)}>
              Retry
            </Button>
          }
        >
          Couldn't load the models on this device, so downloads may look out of date. {watchError}
        </InlineMessage>
      )}
      {watchError === null && rows.length === 0 && <p className="dn-help">No models in the catalogue.</p>}
      {missingSearch !== undefined && (
        <div data-testid="search-model-missing">
          <InlineMessage
            tone="warning"
            action={
              <Button
                size="sm"
                variant="primary"
                icon={<Download {...ICON} aria-hidden="true" />}
                loading={startingSearch}
                disabled={startingSearch}
                onClick={() => downloadSearch()}
              >
                {missingSearch.state.state === "failed" ? "Try again" : "Download"}
              </Button>
            }
          >
            {missingSearch.state.state === "failed"
              ? `The search model couldn't be downloaded: ${missingSearch.state.message} `
              : `The search model isn't on this computer (${formatBytes(missingSearch.size)}). `}
            It lets Almend search project files and chats by meaning, not only by the exact words. Until it is back, project files
            aren't searched. Files that are already indexed keep their search data; after the download only files added meanwhile
            are processed, and nothing is rebuilt.
          </InlineMessage>
        </div>
      )}
      {bestFitFirst(rows)
        .filter((r) => !(r.origin === "hf_cache" && !r.on_list))
        .map((r) => (
          <LocalModelRowView key={r.id} api={api} row={r} onChanged={onReady} copies={copies} compute={compute} />
        ))}
      {rows.some((r) => r.origin === "hf_cache" && !r.on_list) && (
        <>
          <h3 className="local-found">Found on this computer</h3>
          {rows
            .filter((r) => r.origin === "hf_cache" && !r.on_list)
            .map((r) => (
              <LocalModelRowView key={r.id} api={api} row={r} onChanged={onReady} copies={copies} compute={compute} />
            ))}
        </>
      )}
      {hiddenError !== null && <InlineMessage tone="warning">Couldn't read the models you stopped using. {hiddenError}</InlineMessage>}
      {hidden.length > 0 && (
        <>
          <h3 className="local-found">Stopped using</h3>
          <p className="dn-help">Still in your Hugging Face cache; Almend doesn't list or use them.</p>
          {hidden.map((m) => (
            <div key={m.key} className="row" data-testid="hidden-model">
              <div className="row-main">
                <span className="row-title">{cachedName(m.repo) || m.name}</span>
                <span className="dn-help">
                  {m.name} · {formatBytes(m.size)}
                </span>
              </div>
              <div className="row-actions">
                <Button size="sm" aria-label={`Use ${m.name} again`} onClick={() => void useAgain(m)}>
                  Use again
                </Button>
              </div>
            </div>
          ))}
        </>
      )}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
    </section>
  );
}

/** The name a row is shown under: a file found in the cache is its repository's name. */
const shownName = (r: LocalModelRow) => (r.built_in === true ? "Search model" : r.origin === "hf_cache" && !r.on_list ? cachedName(r.repo) || r.name : r.name);

/** The copies of a model on this computer, to compare with each other: the files that are ready, per model and size class. */
export function fileCopies(rows: LocalModelRow[]): FileCopy[] {
  return rows
    .filter((r) => r.state.state === "ready" && r.removing !== true && r.built_in !== true)
    .map((r) => ({ id: r.id, group: `${shownName(r)}|${Math.round(r.params_b)}`, quant: r.quant, size: r.size }));
}

function LocalModelRowView({
  api,
  row,
  onChanged,
  copies,
  compute,
}: {
  api: Api;
  row: LocalModelRow;
  /** The model's tasks or availability changed (Remove, Undo): refresh pickers. */
  onChanged: () => void;
  /** The files on this computer, for saying how this one differs from its other copies (#1726). */
  copies: FileCopy[];
  compute: LocalCompute | null;
}) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const s = row.state;
  const fit = FIT[row.fit.status];
  const nameId = `local-${row.id}`;
  const file: FileCopy = { id: row.id, group: `${shownName(row)}|${Math.round(row.params_b)}`, quant: row.quant, size: row.size };
  const plain = plainLabels(copies).get(row.id);

  const act = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };
  const download = () => act(() => api.downloadModel(row.id));
  const pause = () => act(() => api.pauseDownload(row.id));
  const cancel = () =>
    act(async () => {
      await api.cancelDownload(row.id);
      toast({ tone: "info", title: `Download of ${row.name} cancelled` });
    });
  const undo = () =>
    void api
      .undoRemoveLocalModel(row.id)
      // The row update that follows refreshes the pickers (the removal ended).
      .then(() => toast({ tone: "success", title: `${row.name} restored` }))
      .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
  // Acts at once with Undo (design standard): the file is deleted when the window ends.
  const remove = () =>
    act(async () => {
      await api.removeLocalModel(row.id);
      onChanged();
      toast({
        tone: "info",
        title: `${row.name} removed (${formatBytes(row.size)})`,
        duration: REMOVE_UNDO_MS,
        action: { label: "Undo", onAction: undo },
      });
    });
  // A model in the Hugging Face cache has its own dialog (#1965): stop using it, or delete it.
  const inCache = row.origin === "hf_cache";
  const [cacheDialog, setCacheDialog] = useState(false);
  const stopped = (key: string) => {
    setCacheDialog(false);
    onChanged();
    toast({
      tone: "info",
      title: `${row.name} is no longer used in Almend`,
      duration: REMOVE_UNDO_MS,
      action: {
        label: "Use again",
        onAction: () =>
          void api
            .useLocalModelAgain(key)
            .then(() => {
              onChanged();
              toast({ tone: "success", title: `${row.name} is used again` });
            })
            .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) })),
      },
    });
  };
  const deleted = (done: { freed: number }) => {
    setCacheDialog(false);
    onChanged();
    toast({ tone: "success", title: `${row.name} deleted from the cache (${formatBytes(done.freed)} freed)` });
  };
  // The search model is removed only after the person has read what stops working (#1966).
  const [confirmSearch, setConfirmSearch] = useState(false);
  const removing = row.removing === true;
  const blockedId = `local-${row.id}-blocked`;

  // The in-progress line (design-system §4): bar, size and time, then the icon-only controls,
  // all on one line. `children` are the controls.
  const strip = (body: ReactNode, children: ReactNode) => (
    <div className="dl-strip" data-testid="dl-strip">
      {body}
      <span className="dl-controls">{children}</span>
    </div>
  );
  const bar = (done: number, total: number, label: string) => (
    <>
      <div
        className="dl-bar"
        role="progressbar"
        aria-labelledby={nameId}
        aria-valuemin={0}
        aria-valuemax={total}
        aria-valuenow={done}
        aria-valuetext={label}
      >
        <span style={{ width: `${total > 0 ? Math.min(100, (done / total) * 100) : 0}%` }} />
      </div>
      <span className="dn-help dl-text">{label}</span>
    </>
  );
  const cancelButton = (
    <IconButton
      size="sm"
      label="Cancel download"
      aria-label={`Cancel download of ${row.name}`}
      disabled={busy}
      onClick={() => void cancel()}
    >
      <X {...ICON} aria-hidden="true" />
    </IconButton>
  );

  const blocked = row.blocked ?? null;

  return (
    <div className="row local-row" data-testid="local-model-row" data-state={s.state}>
      <div className="row-main">
        <span className="row-title" id={nameId}>
          {shownName(row)}
          {row.recommended && (
            <>
              {" "}
              <RecommendedBadge />
            </>
          )}
          {!row.on_list && (
            <>
              {" "}
              <NotOnListBadge />
            </>
          )}
          {blocked && (
            <>
              {" "}
              <Badge tone="danger">Blocked by Almend</Badge>
            </>
          )}
        </span>
        {row.built_in !== true && (
          <span className="dn-help mf-sub">
            <span>{[plain, formatBytes(row.size)].filter((x) => x !== undefined).join(" · ")}</span>
            <FileTip
              kind="button"
              id={`${idPart(nameId)}-details`}
              label={`About this file: ${shownName(row)}${plain === undefined ? "" : `, ${plain.split(" · ")[0]}`}`}
              details={fileDetails({
                name: shownName(row),
                quant: row.quant,
                size: row.size,
                paramsB: row.params_b > 0 ? row.params_b : null,
                fit: row.fit,
                compute,
                // Only a copy that is compared in the list has a sentence about it.
                compare: copies.some((c) => c.id === row.id) ? compareSentence(file, copies) : null,
              })}
            />
          </span>
        )}
        {row.built_in === true && (
          <>
            <span className="dn-help">Built in · used for project search</span>
            <span className="dn-help">
              {row.name} · {formatBytes(row.size)}
            </span>
          </>
        )}
        {blocked && (
          <span className="dn-help" data-testid="blocked-note">
            Almend blocked this model on {day(blocked.listed)}: {blocked.reason} It can't be used or downloaded.
          </span>
        )}
        {row.origin !== "catalog" && (
          <>
            <span className="dn-help local-origin">
              {row.origin === "hub" ? "From Hugging Face" : `${uploadLine(row.repo)}, used where it is`}
              {row.location !== null ? (
                <>
                  {" · "}
                  <code>{row.origin === "hf_cache" ? row.location.split(/[\\/]/).pop() : row.location}</code>
                </>
              ) : null}
            </span>
            {!row.on_list && <span className="dn-help">{notOnListNote(row.repo)}</span>}
          </>
        )}
        <span className="local-meta">
          {s.state === "ready" && !removing && (
            <Badge tone="local" icon={<Cpu {...SMALL} aria-hidden="true" />}>
              On this device
            </Badge>
          )}
          <Badge
            tone={fit.tone}
            icon={<Cpu {...SMALL} aria-hidden="true" />}
          >
            {fit.label}
            {row.fit.estimated ? " (estimate)" : ""}
          </Badge>
          <FitReason status={row.fit.status} reason={row.fit.reason} />
        </span>
        <span className="dn-help local-license">
          <span className="local-license-text">
            Licence: {row.license === "" ? "not stated" : row.license} · Model card:
          </span>
          <code title={row.card_url}>{row.card_url.replace(/^https:\/\//, "")}</code>
          <IconButton
            size="sm"
            label="Copy model card link"
            onClick={() =>
              void navigator.clipboard
                ?.writeText(row.card_url)
                .then(() => toast({ tone: "success", title: "Link copied" }))
            }
          >
            <Copy {...ICON} aria-hidden="true" />
          </IconButton>
        </span>
        {row.license_warning && s.state !== "ready" && (
          <InlineMessage tone="warning">
            Check the licence before downloading: it is missing, non-commercial or custom.
          </InlineMessage>
        )}
        {s.state === "verifying" && <span className="dn-help">Checking the file…</span>}
        {s.state === "failed" && (
          <InlineMessage tone="error">{s.message}</InlineMessage>
        )}
        {removing && <span className="dn-help">Removed. The file is deleted in a few seconds.</span>}
        {!removing && row.remove_error != null && (
          <InlineMessage tone="error">Couldn't remove {row.name}. {row.remove_error}</InlineMessage>
        )}
        {s.state === "ready" && !removing && !blocked && row.traits?.kind === "chat" && (
          <ModelCheck api={api} modelId={row.id} modelName={row.name} />
        )}
        {s.state === "ready" && !removing && !inCache && row.remove_blocked !== null && (
          <span className="dn-help" id={blockedId}>
            {row.remove_blocked}
          </span>
        )}
      </div>
      <div className="row-actions local-actions">
        {s.state === "not_downloaded" && !blocked && (
          <Button
            icon={<Download {...ICON} aria-hidden="true" />}
            loading={busy}
            onClick={() => void download()}
            aria-describedby={nameId}
            {...(row.recommended === true ? { "data-tour": "get-model" } : {})}
          >
            {row.built_in === true ? "Download" : "Download model"}
          </Button>
        )}
        {s.state === "failed" && !blocked && (
          <Button icon={<RotateCcw {...ICON} aria-hidden="true" />} loading={busy} onClick={() => void download()}>
            Retry
          </Button>
        )}
        {s.state === "ready" && removing && (
          <Button size="sm" icon={<Undo2 {...ICON} aria-hidden="true" />} aria-label={`Undo removing ${row.name}`} onClick={undo}>
            Undo
          </Button>
        )}
        {s.state === "ready" && !removing && (
          <>
            <IconButton
              size="sm"
              label={inCache ? "Stop using or delete" : "Remove model"}
              aria-label={inCache ? `Stop using or delete ${row.name} (${formatBytes(row.size)})` : `Remove ${shownName(row)} (${formatBytes(row.size)})`}
              disabled={busy || (!inCache && row.remove_blocked !== null)}
              {...(!inCache && row.remove_blocked !== null ? { "aria-describedby": blockedId } : {})}
              onClick={() => (inCache ? setCacheDialog(true) : row.built_in === true ? setConfirmSearch(true) : void remove())}
            >
              <Trash2 {...ICON} aria-hidden="true" />
            </IconButton>
          </>
        )}
        {row.fit.status === "memory_blocked" && s.state === "not_downloaded" && (
          <span className="dn-help local-blocked">
            <TriangleAlert {...SMALL} aria-hidden="true" /> Likely too large
          </span>
        )}
      </div>
      {s.state === "downloading" &&
        strip(
          bar(
            s.done,
            s.total,
            [`${formatBytes(s.done)} of ${formatBytes(s.total)}`, formatEta(s.total - s.done, s.bytes_per_sec)]
              .filter(Boolean)
              .join(" · "),
          ),
          <>
            <IconButton
              size="sm"
              label="Pause download"
              aria-label={`Pause download of ${row.name}`}
              disabled={busy}
              onClick={() => void pause()}
            >
              <Pause {...ICON} aria-hidden="true" />
            </IconButton>
            {cancelButton}
          </>,
        )}
      {s.state === "queued" &&
        strip(
          <span className="dn-help dl-text dl-text-fill">
            {s.resuming ? "Checking the partial download…" : "Starting…"}
          </span>,
          <>
            <IconButton
              size="sm"
              label="Pause download"
              aria-label={`Pause download of ${row.name}`}
              disabled={busy}
              onClick={() => void pause()}
            >
              <Pause {...ICON} aria-hidden="true" />
            </IconButton>
            {cancelButton}
          </>,
        )}
      {s.state === "paused" &&
        strip(
          bar(s.done, s.total, `Paused at ${formatBytes(s.done)} of ${formatBytes(s.total)}`),
          <>
            {!blocked && (
            <IconButton
              size="sm"
              label="Resume download"
              aria-label={`Resume download of ${row.name}`}
              disabled={busy}
              onClick={() => void download()}
            >
              <Play {...ICON} aria-hidden="true" />
            </IconButton>
            )}
            {cancelButton}
          </>,
        )}
      {cacheDialog && (
        <CacheModelDialog
          api={api}
          row={row}
          name={shownName(row)}
          format={formatBytes}
          onClose={() => setCacheDialog(false)}
          onStopped={stopped}
          onDeleted={deleted}
        />
      )}
      {confirmSearch && (
        <ConfirmDialog
          open
          onOpenChange={(o) => {
            if (!o) setConfirmSearch(false);
          }}
          title="Remove the search model?"
          confirmLabel="Remove search model"
          busy={busy}
          onConfirm={() => {
            setConfirmSearch(false);
            void remove();
          }}
        >
          <p>Without the search model:</p>
          <ul>
            <li>Project files are no longer searched, so answers in a project can't use them.</li>
            <li>Search in the sidebar finds only the words you type, not what a chat is about.</li>
            <li>Add-ons that embed text stop working until it is back.</li>
          </ul>
          <p>
            Chats keep working. Almend doesn't download it again by itself. To get it back, use Download on the Search
            model at the top of this list ({formatBytes(row.size)}). You can also undo for a few seconds after removing it.
          </p>
        </ConfirmDialog>
      )}
    </div>
  );
}
