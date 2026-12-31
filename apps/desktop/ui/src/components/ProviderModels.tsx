import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type ModelCatalog, type ModelOption, type ProviderInfo } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { ContextSize } from "./ContextSize";
import { NativeSearch } from "./NativeSearch";
import { Badge, Button, EmptyState, InlineMessage, SearchField, Skeleton, Switch } from "./primitives";

/** Where a model is used: the task slots it fills and how many chats name it (#1964). */
interface Uses {
  newChats: boolean;
  background: boolean;
  chats: number;
}

function usesOf(ref: string, catalog: ModelCatalog, chats: Record<string, number>): Uses {
  return {
    newChats: catalog.settings.slots["chat"] === ref,
    background: catalog.settings.slots["fast"] === ref,
    chats: chats[ref] ?? 0,
  };
}

const inUse = (u: Uses) => u.newChats || u.background || u.chats > 0;

function useBadges(u: Uses): string[] {
  const out: string[] = [];
  if (u.newChats) out.push("New chats");
  if (u.background) out.push("Background jobs");
  if (u.chats > 0) out.push(u.chats === 1 ? "Used in 1 chat" : `Used in ${u.chats} chats`);
  return out;
}

/** A turn-off that waits for the person: the models, and those of them in use. */
interface Pending {
  refs: string[];
  used: { ref: string; name: string; uses: Uses }[];
}

/**
 * A provider's models, once its key is saved (#219, #1138, #1964). Each model has its own switch, on by default:
 * off, it isn't offered anywhere a model is chosen. Dated versions sit in their model's group. A search and Turn all
 * on / off for long lists. Turning off a model in use asks first and says what happens; nothing switches to another
 * model.
 */
export function ProviderModels({
  api,
  catalog,
  provider,
  onCatalog,
  searchNote,
}: {
  api: Api;
  catalog: ModelCatalog;
  provider: ProviderInfo;
  onCatalog: (c: ModelCatalog) => void;
  searchNote: string;
}) {
  const countId = useId();
  const [query, setQuery] = useState("");
  const [chats, setChats] = useState<Record<string, number>>({});
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<{ ref: string | null; message: string } | null>(null);
  const [retrying, setRetrying] = useState(false);
  // Where focus goes when the turn-off dialog closes: the switch or button that opened it.
  const returnTo = useRef<HTMLElement | null>(null);
  useEffect(() => {
    let alive = true;
    api.modelUses().then(
      (u) => alive && setChats(u),
      () => alive && setChats({}),
    );
    return () => {
      alive = false;
    };
  }, [api, catalog]);

  const prefix = `${provider.name} · `;
  const nameOf = (m: ModelOption) => m.label.replace(prefix, "");
  const models = catalog.models.filter((m) => m.model_ref.startsWith(`byok:${provider.id}:`));
  const tops = models.filter((m) => m.dated_of == null || !models.some((x) => x.model_ref === m.dated_of));
  const datedOf = useMemo(() => {
    const map = new Map<string, ModelOption[]>();
    for (const m of models) {
      if (m.dated_of == null) continue;
      map.set(m.dated_of, [...(map.get(m.dated_of) ?? []), m]);
    }
    return map;
  }, [models]);

  const q = query.trim().toLowerCase();
  const matches = (m: ModelOption) => q === "" || nameOf(m).toLowerCase().includes(q);
  // A group shows when its model or one of its dated versions matches; a match in the dated versions opens it.
  const shown = tops.flatMap((t) => {
    const kids = (datedOf.get(t.model_ref) ?? []).filter(matches);
    if (!matches(t) && kids.length === 0) return [];
    return [{ top: t, kids: q === "" ? (datedOf.get(t.model_ref) ?? []) : kids, opened: q !== "" ? kids.length > 0 : open.has(t.model_ref) }];
  });
  // What Turn all acts on: every model, or with a search, the models it shows.
  const scope = q === "" ? models : shown.flatMap((g) => [...(matches(g.top) ? [g.top] : []), ...g.kids]);
  const switchable = (m: ModelOption) => m.available || m.off === true;
  const target = scope.filter(switchable);
  // The buttons say how many models they will change, no more.
  const toOn = target.filter((m) => !m.available);
  const toOff = target.filter((m) => m.available);
  const onCount = models.filter((m) => m.available).length;
  const count =
    q === ""
      ? `${models.length} ${models.length === 1 ? "model" : "models"} · ${onCount} on`
      : scope.length === 0
        ? "No models shown"
        : `${scope.length} ${scope.length === 1 ? "model" : "models"} shown · ${scope.filter((m) => m.available).length} on`;

  const apply = async (refs: string[], on: boolean) => {
    if (refs.length === 0) return;
    setBusy(true);
    setFailed(null);
    try {
      await api.setModelsOn(refs, on);
      onCatalog(await api.listModels());
      setPending(null);
    } catch (e: unknown) {
      setFailed({ ref: refs.length === 1 ? (refs[0] ?? null) : null, message: errorMessage(e) });
      setPending(null);
    } finally {
      setBusy(false);
    }
  };

  const turn = (list: ModelOption[], on: boolean, from: HTMLElement | null) => {
    returnTo.current = from;
    const refs = list.map((m) => m.model_ref);
    if (on) return void apply(refs, true);
    const used = list
      .map((m) => ({ ref: m.model_ref, name: nameOf(m), uses: usesOf(m.model_ref, catalog, chats) }))
      .filter((u) => inUse(u.uses));
    if (used.length === 0) return void apply(refs, false);
    setPending({ refs, used });
  };

  if (provider.models_error !== null) {
    return (
      <InlineMessage
        tone="error"
        action={
          <Button
            variant="secondary"
            size="sm"
            disabled={retrying}
            onClick={() => {
              setRetrying(true);
              api
                .refreshProviderModels(provider.id)
                .then(onCatalog, (e: unknown) => setFailed({ ref: null, message: errorMessage(e) }))
                .finally(() => setRetrying(false));
            }}
          >
            Try again
          </Button>
        }
      >
        {provider.models_error} Your choices are kept.
      </InlineMessage>
    );
  }

  const toolbar = (
    <div className="filter-bar provider-models-bar">
      <SearchField
        wide
        label="Find a model"
        value={query}
        disabled={provider.models_listing}
        aria-describedby={countId}
        onChange={(e) => setQuery(e.target.value)}
      />
      <span id={countId} className="dn-help" role="status" aria-live="polite">
        {provider.models_listing ? "Getting the models…" : count}
      </span>
      <Button
        variant="secondary"
        size="sm"
        disabled={busy || provider.models_listing || toOn.length === 0}
        onClick={(e) => turn(toOn, true, e.currentTarget)}
      >
        {q === "" || toOn.length === 0 ? "Turn all on" : `Turn on ${toOn.length} shown`}
      </Button>
      <Button
        variant="secondary"
        size="sm"
        disabled={busy || provider.models_listing || toOff.length === 0}
        onClick={(e) => turn(toOff, false, e.currentTarget)}
      >
        {q === "" || toOff.length === 0 ? "Turn all off" : `Turn off ${toOff.length} shown`}
      </Button>
    </div>
  );

  if (provider.models_listing && models.length === 0) {
    return (
      <>
        {toolbar}
        <Skeleton kind="block" />
        <Skeleton kind="block" />
        <Skeleton kind="block" />
      </>
    );
  }
  if (models.length === 0) return null;

  const row = (m: ModelOption, dated: boolean) => {
    const name = nameOf(m);
    const uses = usesOf(m.model_ref, catalog, chats);
    const badges = useBadges(uses);
    const usesId = `${countId}-${m.model_ref}`;
    const kids = dated ? [] : (datedOf.get(m.model_ref) ?? []);
    const group = shown.find((g) => g.top.model_ref === m.model_ref);
    const on = m.available;
    return (
      <li key={m.model_ref} className={dated ? "model-row model-row-dated" : "model-row"} data-testid="provider-model">
        <div className="model-row-head">
          <div className="model-row-name">
            <span className="row-title">{name}</span>
            {on && <ContextSize api={api} modelRef={m.model_ref} name={name} provider={provider.name} />}
            {!on && m.off !== true && <span className="dn-help">{m.note ?? "Not in this build yet"}</span>}
            {badges.length > 0 && (
              <span id={usesId} className="model-row-uses">
                {badges.map((b) => (
                  <Badge key={b}>{b}</Badge>
                ))}
              </span>
            )}
          </div>
          {switchable(m) && (
            <div className="row-actions">
              <Switch
                compact
                label=""
                ariaLabel={`Use ${name}`}
                describedBy={badges.length > 0 ? usesId : undefined}
                checked={on}
                disabled={busy}
                onCheckedChange={(v) => turn([m], v, document.querySelector<HTMLElement>(`[aria-label="Use ${CSS.escape(name)}"]`))}
              />
            </div>
          )}
        </div>
        {on && (
          <div className="model-row-secondary">
            <NativeSearch api={api} modelRef={m.model_ref} name={name} />
          </div>
        )}
        {m.off === true && <p className="dn-help">Off: not offered in chats.</p>}
        {failed?.ref === m.model_ref && <p className="dn-field-error">{failed.message}</p>}
        {kids.length > 0 && group !== undefined && (
          <>
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={group.opened}
              aria-controls={`${countId}-dated-${m.model_ref}`}
              disabled={q !== ""}
              onClick={() =>
                setOpen((o) => {
                  const n = new Set(o);
                  if (n.has(m.model_ref)) n.delete(m.model_ref);
                  else n.add(m.model_ref);
                  return n;
                })
              }
            >
              {kids.length === 1 ? "1 dated version" : `${kids.length} dated versions`} · {kids.filter((k) => k.available).length} on
            </Button>
            {
              <ul
                hidden={!group.opened}
                id={`${countId}-dated-${m.model_ref}`}
                className="provider-models provider-models-dated"
                aria-label={`Dated versions of ${name}`}
              >
                {group.kids.map((k) => row(k, true))}
              </ul>
            }
          </>
        )}
      </li>
    );
  };

  const exceptUsed = pending === null ? [] : pending.refs.filter((r) => !pending.used.some((u) => u.ref === r));
  return (
    <>
      {toolbar}
      {models.some((m) => m.available) && (
        <InlineMessage tone="info">
          <strong>Models that search the web.</strong> {searchNote}
        </InlineMessage>
      )}
      {failed !== null && failed.ref === null && <InlineMessage tone="error">{failed.message}</InlineMessage>}
      {shown.length === 0 ? (
        <EmptyState
          title={`No model matches ‘${query.trim()}’.`}
          action={
            <Button variant="secondary" size="sm" onClick={() => setQuery("")}>
              Clear search
            </Button>
          }
        >
          Check the spelling, or clear the search to see every model.
        </EmptyState>
      ) : (
        <ul className="provider-models" aria-label={`${provider.name} models`}>
          {shown.map((g) => row(g.top, false))}
        </ul>
      )}
      <ConfirmDialog
        open={pending !== null}
        onOpenChange={(o) => {
          if (!o && !busy) setPending(null);
        }}
        title={
          pending === null
            ? ""
            : pending.refs.length === 1
              ? `Turn off ${pending.used[0]?.name ?? ""}?`
              : `Turn off ${pending.refs.length} models?`
        }
        confirmLabel="Turn off"
        cancelLabel="Keep on"
        confirmVariant="primary"
        busy={busy}
        returnFocusTo={returnTo}
        onConfirm={() => pending !== null && void apply(pending.refs, false)}
      >
        {pending !== null && (
          <>
            <ul>
              {pending.used.flatMap((u) => {
                const who = pending.used.length > 1 ? `${u.name}: ` : "";
                const out = [];
                if (u.uses.newChats)
                  out.push(
                    <li key={`${u.ref}-n`}>
                      {who}
                      <strong>New chats</strong> use it. New chats will ask you to choose a model in Settings › Models until
                      you do.
                    </li>,
                  );
                if (u.uses.background)
                  out.push(
                    <li key={`${u.ref}-b`}>
                      {who}
                      <strong>Background jobs</strong> use it. They wait, with a message, until you choose another model.
                    </li>,
                  );
                if (u.uses.chats > 0)
                  out.push(
                    <li key={`${u.ref}-c`}>
                      {who}
                      <strong>{u.uses.chats === 1 ? "1 chat" : `${u.uses.chats} chats`}</strong>{" "}
                      {u.uses.chats === 1 ? "uses" : "use"} it. {u.uses.chats === 1 ? "It keeps its" : "They keep their"}{" "}
                      messages; when you next send in {u.uses.chats === 1 ? "it" : "one"}, it asks you to choose another
                      model.
                    </li>,
                  );
                return out;
              })}
            </ul>
            <p className="dn-help">Almend never puts another model in its place.</p>
            {exceptUsed.length > 0 && (
              <Button variant="secondary" size="sm" disabled={busy} onClick={() => void apply(exceptUsed, false)}>
                Turn off the {exceptUsed.length} not in use
              </Button>
            )}
          </>
        )}
      </ConfirmDialog>
    </>
  );
}
