import { ChevronDown, ChevronLeft, ChevronRight, CircleOff, Hand, OctagonAlert, ShieldAlert, ShieldQuestion } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import {
  type AddonViewSummary,
  errorCode,
  errorMessage,
  type AddonBudget,
  type AddonConsentRequest,
  type AddonDetail,
  type AddonJob,
  type AddonPermissionView,
  type AddonSummary,
  type CloudConsentBegun,
  type HeldCall,
  type MissedRunRule,
} from "../ipc/types";
import { AddonConsent } from "./AddonConsent";
import { AddonTools } from "./AddonTools";
import { NodeAddonsCard } from "./NodeAddons";
import { ConfirmDialog } from "./ConfirmDialog";
import {
  dayText,
  isOverBudget,
  originHelp,
  permissionHelp,
  permissionLabel,
  CLOUD_HELP_BOTH,
  CLOUD_HELP_CHAT,
  ruleLabel,
  runText,
  scheduleText,
  sortPermissions,
  timeText,
  tokensText,
} from "./addonText";
import { Badge, Button, ICON, InlineMessage, Select, Skeleton, Switch, TextField } from "./primitives";
import { useToast } from "./toast";

const BADGE_ICON = { size: 12, strokeWidth: 1.5 } as const;

type Load<T> = { kind: "loading" } | { kind: "error"; message: string } | { kind: "ready"; value: T };

function useLoad<T>(fetch: () => Promise<T>) {
  const [load, setLoad] = useState<Load<T>>({ kind: "loading" });
  const reload = useCallback(
    async (quiet = false) => {
      if (!quiet) setLoad({ kind: "loading" });
      try {
        setLoad({ kind: "ready", value: await fetch() });
      } catch (e) {
        setLoad({ kind: "error", message: errorMessage(e) });
      }
    },
    [fetch],
  );
  return [load, reload] as const;
}

/**
 * Settings › Add-ons (design system: AddonsSettings): the add-ons built into this copy, and
 * one add-on's page with what it may do and its background jobs. Shown only in a build
 * with add-ons.
 */
export function AddonsPage({
  api,
  open: initialOpen,
  settingsViews = [],
  renderView,
}: {
  api: Api;
  open?: string | undefined;
  /** The views add-ons placed in their own page here. */
  settingsViews?: AddonViewSummary[] | undefined;
  renderView?: ((v: AddonViewSummary) => ReactNode) | undefined;
}) {
  const [open, setOpen] = useState<string | null>(initialOpen ?? null);
  const [list, reloadList] = useLoad(useCallback(() => api.addonsList(), [api]));
  const [paused, setPaused] = useState<boolean | null>(null);
  const toast = useToast();
  const openButtons = useRef(new Map<string, HTMLButtonElement>());
  const [version, setVersion] = useState(0);
  // "Set budget" on an add-on's page comes back here and asks the budget card for its field.
  const [budgetAsk, setBudgetAsk] = useState(0);

  useEffect(() => {
    void reloadList();
    api
      .addonsPaused()
      .then(setPaused)
      .catch(() => setPaused(null));
    // Jobs ran, calls were held or answered: reload what is shown.
    void api.addonsWatch(() => {
      void reloadList(true);
      setVersion((v) => v + 1);
    });
  }, [api, reloadList]);

  const back = () => {
    const id = open;
    setOpen(null);
    void reloadList(true);
    requestAnimationFrame(() => (id === null ? undefined : openButtons.current.get(id)?.focus()));
  };

  if (open !== null) {
    return (
      <AddonPage
        api={api}
        id={open}
        version={version}
        views={settingsViews.filter((v) => v.addon === open)}
        renderView={renderView}
        onBack={back}
        onSetBudget={() => {
          setOpen(null);
          void reloadList(true);
          setBudgetAsk((n) => n + 1);
        }}
      />
    );
  }

  const anyJobs = list.kind === "ready" && list.value.some((a) => a.has_jobs);
  return (
    <>
    <section className="card" aria-label="Add-ons in this copy of Almend" aria-busy={list.kind === "loading"}>
      <p className="dn-help">
        Built into this copy of Almend. They follow the same rules as everything else: tools ask before they change
        things, and Delete all local data removes their data too.
      </p>
      {anyJobs && paused !== null && (
        <Switch
          label="Pause all background jobs"
          description="Stops every job, catch-up run and pending “Run now?” question until you turn it back on."
          checked={paused}
          onCheckedChange={(v) => {
            setPaused(v);
            api.addonsSetPaused(v).catch((e: unknown) => {
              setPaused(!v);
              toast({ tone: "error", title: `Couldn't change that. ${errorMessage(e)}` });
            });
          }}
        />
      )}
      {list.kind === "loading" && (
        <>
          <div className="row">
            <div className="row-main">
              <Skeleton width="40%" />
            </div>
          </div>
          <div className="row">
            <div className="row-main">
              <Skeleton width="35%" />
            </div>
          </div>
        </>
      )}
      {list.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void reloadList()}>
              Retry
            </Button>
          }
        >
          Couldn't load your add-ons. {list.message}
        </InlineMessage>
      )}
      {list.kind === "ready" && (
        <ul className="addon-list">
          {list.value.map((a) => (
            <li key={a.id} className="row" data-testid={`addon-row-${a.id}`}>
              <div className="row-main">
                <span className="row-title">
                  {a.name} <StatusBadge a={a} paused={paused === true} />
                </span>
                <span className="dn-help">
                  {a.state === "not_running" && a.reason !== null
                    ? a.reason
                    : a.cloud_refused !== null
                      ? firstSentence(a.cloud_refused)
                      : `Version ${a.version}`}
                </span>
              </div>
              <div className="row-actions">
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={`Open ${a.name}`}
                  ref={(el) => {
                    if (el === null) openButtons.current.delete(a.id);
                    else openButtons.current.set(a.id, el);
                  }}
                  onClick={() => setOpen(a.id)}
                >
                  Open
                  <ChevronRight {...ICON} aria-hidden="true" />
                </Button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
    {anyJobs && <BudgetCard api={api} version={version} ask={budgetAsk} />}
    <NodeAddonsCard api={api} />
    </>
  );
}

const MIN_BUDGET = 1000;

/** A whole number from what was typed ("12,400", "12 400"), or null. */
function parseTokens(text: string): number | null {
  // Commas, spaces and underscores group digits; a dot only as a thousands separator
  // ("1.500"), so "1500.5" is refused, not read as 15005.
  const t = text.trim();
  const digits = /^\d{1,3}(\.\d{3})+$/.test(t) ? t.replace(/\./g, "") : t.replace(/[\s,_]/g, "");
  if (!/^\d+$/.test(digits)) return null;
  const n = Number(digits);
  return Number.isSafeInteger(n) ? n : null;
}

/**
 * The daily token budget (design system: AddonsSettings, #314): one limit for the background
 * jobs of every add-on together. No job can be turned on without one.
 */
function BudgetCard({ api, version, ask }: { api: Api; version: number; ask: number }) {
  const toast = useToast();
  const [view, reload] = useLoad(useCallback(() => api.addonsBudget(), [api]));
  const [on, setOn] = useState(false);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [announce, setAnnounce] = useState("");
  // The number the switch brings back after being turned off.
  const remembered = useRef<number | null>(null);
  const field = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (version > 0) void reload(true);
  }, [version, reload]);

  useEffect(() => {
    if (view.kind !== "ready") return;
    const t = view.value.tokens;
    if (t === null) return;
    setOn(true);
    remembered.current = t;
    setText((typed) => (parseTokens(typed) === t ? typed : t.toLocaleString()));
  }, [view]);

  // "Set budget" from a job: the switch goes on and the field is ready, nothing is saved yet.
  useEffect(() => {
    if (ask === 0) return;
    setOn(true);
    requestAnimationFrame(() => field.current?.focus());
  }, [ask]);

  const save = async (value: string) => {
    if (value.trim() === "") return;
    const n = parseTokens(value);
    if (n === null || n < MIN_BUDGET) {
      setError(`Enter a whole number of ${MIN_BUDGET.toLocaleString()} or more.`);
      return;
    }
    setError(null);
    if (view.kind === "ready" && view.value.tokens === n) return;
    try {
      await api.addonsSetBudget(n);
      setAnnounce("Budget saved");
      remembered.current = n;
      setText(n.toLocaleString());
      await reload(true);
    } catch (e) {
      toast({ tone: "error", title: `Couldn't save the budget. ${errorMessage(e)}` });
    }
  };

  const toggle = async (next: boolean) => {
    setOn(next);
    setError(null);
    try {
      if (!next) {
        await api.addonsSetBudget(null);
        setAnnounce("Limit removed");
      } else if (remembered.current !== null) {
        await api.addonsSetBudget(remembered.current);
        setText(remembered.current.toLocaleString());
        setAnnounce("Budget saved");
      } else {
        requestAnimationFrame(() => field.current?.focus());
      }
      await reload(true);
    } catch (e) {
      setOn(!next);
      toast({ tone: "error", title: `Couldn't change that. ${errorMessage(e)}` });
    }
  };

  const b: AddonBudget | null = view.kind === "ready" ? view.value : null;
  const limit = b?.tokens ?? null;
  const reached = b !== null && limit !== null && b.used_today >= limit;
  return (
    <section className="card" aria-labelledby="addon-budget-h" data-testid="addon-budget">
      <h3 id="addon-budget-h">Daily token budget</h3>
      <p className="dn-help">
        Counts the tokens background jobs send to your models and get back, all add-ons together. A run that wouldn't fit
        doesn't start. A run that has started always finishes.
      </p>
      {reached && b !== null && b.reached_at !== null && (
        <InlineMessage tone="warning">
          Daily budget reached at {timeText(b.reached_at)}. Background jobs run again tomorrow, or raise the budget.
        </InlineMessage>
      )}
      {view.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void reload()}>
              Retry
            </Button>
          }
        >
          Couldn't read today's token use. {view.message}
        </InlineMessage>
      )}
      <Switch label="Limit tokens a day" checked={on} onCheckedChange={(v) => void toggle(v)} />
      {on && (
        <TextField
          ref={field}
          label="Tokens a day"
          inputMode="numeric"
          autoComplete="off"
          value={text}
          error={error}
          help={
            b === null
              ? undefined
              : b.suggested === null
                ? "Your jobs haven't used any tokens in the last 7 days."
                : `Your jobs used at most ${b.suggested.toLocaleString()} tokens on one day in the last 7 days.`
          }
          onChange={(e) => {
            setText(e.target.value);
            setError(null);
          }}
          onBlur={(e) => void save(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void save(e.currentTarget.value);
          }}
        />
      )}
      {b !== null &&
        (limit !== null ? (
          <div className="dl-progress">
            <div
              className="dl-bar"
              role="meter"
              aria-label="Tokens used today"
              aria-valuemin={0}
              aria-valuemax={limit}
              aria-valuenow={Math.min(b.used_today, limit)}
              aria-valuetext={`${b.used_today.toLocaleString()} of ${limit.toLocaleString()} tokens used today`}
            >
              <span style={{ width: `${Math.min(100, (b.used_today / limit) * 100)}%` }} />
            </div>
            <span className="dn-help">
              {b.used_today.toLocaleString()} of {limit.toLocaleString()} tokens used today
            </span>
          </div>
        ) : (
          <span className="dn-help">{b.used_today.toLocaleString()} tokens used today</span>
        ))}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
    </section>
  );
}

function StatusBadge({ a, paused }: { a: AddonSummary; paused: boolean }) {
  if (a.state === "not_running")
    return (
      <Badge tone="danger" icon={<OctagonAlert {...BADGE_ICON} aria-hidden="true" />}>
        Not running
      </Badge>
    );
  if (a.state === "off")
    return (
      <Badge icon={<CircleOff {...BADGE_ICON} aria-hidden="true" />}>
        Off
      </Badge>
    );
  if (a.waiting > 0)
    return (
      <Badge tone="warning" icon={<Hand {...BADGE_ICON} aria-hidden="true" />}>
        Waiting for you · {a.waiting}
      </Badge>
    );
  if (a.needs_consent)
    return (
      <Badge tone="warning" icon={<ShieldQuestion {...BADGE_ICON} aria-hidden="true" />}>
        Needs your OK
      </Badge>
    );
  if (a.budget_reached !== null)
    return (
      <Badge tone="warning" icon={<OctagonAlert {...BADGE_ICON} aria-hidden="true" />}>
        Budget reached · {timeText(a.budget_reached)}
      </Badge>
    );
  if (paused && a.has_jobs) return <Badge>Paused</Badge>;
  return null;
}

function AddonPage({
  api,
  id,
  version,
  views,
  renderView,
  onBack,
  onSetBudget,
}: {
  api: Api;
  id: string;
  version: number;
  views: AddonViewSummary[];
  renderView: ((v: AddonViewSummary) => ReactNode) | undefined;
  onBack: () => void;
  onSetBudget: () => void;
}) {
  const toast = useToast();
  const [detail, reload] = useLoad(useCallback(() => api.addonDetail(id), [api, id]));
  const [consent, setConsent] = useState<AddonConsentRequest | null>(null);
  const [announce, setAnnounce] = useState("");
  // "Let ‹add-on› use cloud models?", from the switch or from "Review…" on a refused run.
  const [cloudAsk, setCloudAsk] = useState<CloudConsentBegun | null>(null);
  const [cloudError, setCloudError] = useState<string | null>(null);
  // The job whose switch stayed off because no daily token budget is set.
  const [needsBudget, setNeedsBudget] = useState<string | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    void reload(version > 0);
  }, [reload, version]);
  useEffect(() => heading.current?.focus(), [detail.kind === "ready"]);

  const act = async (what: Promise<unknown>, done?: string): Promise<boolean> => {
    let ok = true;
    try {
      await what;
      if (done !== undefined) setAnnounce(done);
    } catch (e) {
      ok = false;
      toast({ tone: "error", title: errorMessage(e) });
    }
    await reload(true);
    return ok;
  };

  const turnJob = async (job: AddonJob, on: boolean) => {
    try {
      await api.addonSetJobEnabled(id, job.id, on);
      setNeedsBudget(null);
      setAnnounce(`${job.name} ${on ? "on" : "off"}`);
    } catch (e) {
      if (errorCode(e) === "budget_required") setNeedsBudget(job.id);
      else toast({ tone: "error", title: errorMessage(e) });
    }
    await reload(true);
  };

  const askConsent = async () => {
    try {
      const pending = await api.addonsPendingConsent();
      const mine = pending.find((p) => p.id === id);
      if (mine !== undefined) setConsent(mine);
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  const askCloud = async () => {
    setCloudError(null);
    try {
      setCloudAsk(await api.addonCloudConsentBegin(id));
    } catch (e) {
      setCloudError(errorMessage(e));
    }
  };

  const backButton = (
    <Button variant="ghost" size="sm" onClick={onBack} icon={<ChevronLeft {...ICON} aria-hidden="true" />}>
      Add-ons
    </Button>
  );

  if (detail.kind === "loading")
    return (
      <div className="addon-page" aria-busy="true">
        {backButton}
        <div className="card">
          <Skeleton width="30%" />
          <Skeleton kind="block" />
        </div>
      </div>
    );
  if (detail.kind === "error")
    return (
      <div className="addon-page">
        {backButton}
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void reload()}>
              Retry
            </Button>
          }
        >
          Couldn't load this add-on. {detail.message}
        </InlineMessage>
      </div>
    );

  const d: AddonDetail = detail.value;
  const a = d.summary;
  const running = a.state !== "not_running";
  const newPerms = d.permissions.filter((p) => !p.asked).length;

  return (
    <div className="addon-page" data-testid={`addon-page-${a.id}`}>
      {backButton}
      <div className="addon-head">
        <div>
          <h2 ref={heading} tabIndex={-1} className="addon-title">
            {a.name}
          </h2>
          <p className="dn-help">Version {a.version}</p>
        </div>
        {running && (
          <Switch
            label={`Use ${a.name}`}
            checked={a.state === "running"}
            onCheckedChange={(v) => void act(api.addonSetEnabled(a.id, v), v ? `${a.name} is on` : `${a.name} is off`)}
          />
        )}
      </div>
      {!running && a.reason !== null && <InlineMessage tone="error">{a.reason}</InlineMessage>}
      {running && a.cloud_refused !== null && (
        <InlineMessage
          tone="warning"
          action={
            a.cloud_review ? (
              <Button size="sm" onClick={() => void askCloud()}>
                Review…
              </Button>
            ) : undefined
          }
        >
          {a.cloud_refused}
        </InlineMessage>
      )}
      {cloudError !== null && cloudAsk === null && <InlineMessage tone="error">{cloudError}</InlineMessage>}
      {running && a.budget_reached !== null && (
        <InlineMessage
          tone="warning"
          action={
            <Button size="sm" onClick={onSetBudget}>
              Change budget
            </Button>
          }
        >
          Daily budget reached at {timeText(a.budget_reached)}. Its jobs run again tomorrow, or raise the budget.
        </InlineMessage>
      )}

      {d.permissions.length > 0 && (
        <section className="card" aria-labelledby="addon-perms-h">
          <h3 id="addon-perms-h">What it may do</h3>
          {running && a.needs_consent && newPerms > 0 && (
            <InlineMessage
              tone="warning"
              action={
                <Button size="sm" onClick={() => void askConsent()}>
                  Review
                </Button>
              }
            >
              {d.permissions.every((p) => !p.asked)
                ? `${a.name} hasn't been allowed anything yet.`
                : `Version ${a.version} asks for ${newPerms} more permission${newPerms === 1 ? "" : "s"}.`}
            </InlineMessage>
          )}
          {sortPermissions(d.permissions).map((p) => (
            <div key={p.permission}>
              <PermissionRow
                view={p}
                detail={d}
                disabled={!running}
                onChange={(on) => {
                  if (on && !p.asked) void askConsent();
                  else
                    void act(
                      api.addonSetPermission(a.id, p.permission, on),
                      `${permissionLabel(p.permission)} ${on ? "turned on" : "turned off"}`,
                    );
                }}
              />
              {p.permission === "tools.call" &&
                (d.origins ?? []).map((o) => (
                  <Switch
                    key={o.origin}
                    label={`Read what ${o.service} returns`}
                    description={originHelp(a.name, o.service, o.granted)}
                    checked={o.granted}
                    disabled={!running}
                    onCheckedChange={(on) =>
                      void act(
                        api.addonSetOriginGrant(a.id, o.origin, on),
                        on
                          ? `${a.name} can read what ${o.service} returns`
                          : `${a.name} no longer reads ${o.service}. What it kept from ${o.service} was removed.`,
                      ).then((ok) => {
                        if (ok && !on) toast({ tone: "info", title: `${a.name} no longer reads ${o.service}. What it kept from ${o.service} was removed.` });
                      })
                    }
                  />
                ))}
              {p.permission === "models" && (
                <LocalOnlyRow
                  api={api}
                  id={a.id}
                  name={a.name}
                  on={d.models_local_only}
                  coversBackground={d.cloud_covers_background}
                  allowed={p.allowed}
                  disabled={!running}
                  act={act}
                  onAsk={() => void askCloud()}
                />
              )}
            </div>
          ))}
        </section>
      )}

      {d.tools.length > 0 && (
        <AddonTools
          api={api}
          id={a.id}
          name={a.name}
          tools={d.tools}
          off={!running || a.state === "off"}
          onChanged={() => void reload(true)}
        />
      )}

      {d.jobs.length > 0 && (
        <section className="card" aria-labelledby="addon-jobs-h">
          <h3 id="addon-jobs-h">Background jobs</h3>
          <p className="dn-help">Jobs run while Almend is open. They never approve anything on their own.</p>
          {d.jobs.map((j) => (
            <JobRow
              key={j.id}
              job={j}
              held={d.held.filter((h) => h.job_id === j.id)}
              addonName={a.name}
              disabled={!running || a.state === "off"}
              onEnabled={(on) => void turnJob(j, on)}
              needsBudget={needsBudget === j.id ? onSetBudget : null}
              onRule={(r) => void act(api.addonSetMissedRule(a.id, j.id, r))}
              onAnswer={(runNow) =>
                void act(api.addonAnswerQuestion(a.id, j.id, runNow), runNow ? `${j.name} runs now` : `${j.name} skipped`)
              }
              onHeld={(h, approve) =>
                void act(api.addonAnswerHeld(h.id, approve, h.arguments_sha256), approve ? "Allowed once" : "Dismissed")
              }
            />
          ))}
        </section>
      )}

      {renderView !== undefined && views.map((v) => <div key={v.view}>{renderView(v)}</div>)}

      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
      <CloudConsentQuestion
        api={api}
        id={a.id}
        name={a.name}
        begun={cloudAsk}
        onClose={() => setCloudAsk(null)}
        act={act}
      />
      {consent !== null && (
        <AddonConsent
          api={api}
          request={consent}
          onDone={() => {
            setConsent(null);
            void reload(true);
          }}
        />
      )}
    </div>
  );
}

/** The first sentence of a message, for an add-on's row in the list. */
function firstSentence(text: string): string {
  const i = text.indexOf(". ");
  return i === -1 ? text : text.slice(0, i + 1);
}

/**
 * "Local models only" under "Use your models" (Design System v49, AddonsSettings): on by
 * default, disabled while the permission is off. Turning it off opens the question
 * ([`CloudConsentQuestion`]), which the page owns, as "Review…" opens it too.
 */
function LocalOnlyRow({
  api,
  id,
  name,
  on,
  coversBackground,
  allowed,
  disabled,
  act,
  onAsk,
}: {
  api: Api;
  id: string;
  name: string;
  on: boolean;
  /** The cloud consent names the Chat and the Background model's providers. */
  coversBackground: boolean;
  allowed: boolean;
  disabled: boolean;
  act: (what: Promise<unknown>, done?: string) => Promise<unknown>;
  onAsk: () => void;
}) {
  const help = !allowed
    ? "Allow “Use your models” first."
    : on
      ? `${name} uses your Chat model only when it runs on this computer.`
      : coversBackground
        ? CLOUD_HELP_BOTH
        : CLOUD_HELP_CHAT;
  return (
    <Switch
      label="Local models only"
      ariaLabel={`Local models only for ${name}`}
      description={help}
      checked={on}
      disabled={disabled || !allowed}
      onCheckedChange={(v) => {
        if (v) void act(api.addonSetModelsLocalOnly(id, true), `Local models only is on for ${name}`);
        else onAsk();
      }}
    />
  );
}

/** The question's body: the approved text names the providers of the Chat and Background models. */
export function cloudQuestionBody(name: string, b: CloudConsentBegun): string {
  // No cloud Background model: the dialog that shipped before, word for word.
  if (b.background_provider === null)
    return `What ${name} reads (your chats, files or tool results) may then be sent to your Chat model’s provider.`;
  const to =
    b.chat_provider !== null && b.background_provider !== null
      ? `your Chat model’s provider (${b.chat_provider}) and your Background model’s provider (${b.background_provider})`
      : `your Background model’s provider (${b.background_provider})`;
  return `${name} reads your mail and other content. If you allow this, what it reads may be sent to ${to}. Each provider’s terms apply.`;
}

/**
 * "Let ‹add-on› use cloud models?": asked once per add-on, naming the Chat and the Background
 * model's providers. Open while `begun` is set; the one-time consent in it is what turning
 * "Local models only" off needs. "Keep local only" is the default.
 */
function CloudConsentQuestion({
  api,
  id,
  name,
  begun,
  onClose,
  act,
}: {
  api: Api;
  id: string;
  name: string;
  begun: CloudConsentBegun | null;
  onClose: () => void;
  act: (what: Promise<unknown>, done?: string) => Promise<unknown>;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <ConfirmDialog
      open={begun !== null}
      onOpenChange={(o) => {
        if (!o && !busy) {
          setError(null);
          onClose();
        }
      }}
      title={begun?.background_provider === null ? `Let ${name} use a cloud model?` : `Let ${name} use cloud models?`}
      cancelLabel="Keep local only"
      confirmLabel={begun?.background_provider === null ? "Allow cloud" : "Allow cloud models"}
      busy={busy}
      error={error}
      onConfirm={() => {
        if (begun === null) return;
        setBusy(true);
        setError(null);
        void api
          .addonSetModelsLocalOnly(id, false, begun.token)
          .then(() => act(Promise.resolve(), `${name} may use cloud models`))
          .then(onClose)
          .catch((e: unknown) => setError(errorMessage(e)))
          .finally(() => setBusy(false));
      }}
    >
      <p>{begun === null ? null : cloudQuestionBody(name, begun)}</p>
    </ConfirmDialog>
  );
}

function PermissionRow({
  view,
  detail,
  disabled,
  onChange,
}: {
  view: AddonPermissionView;
  detail: AddonDetail;
  disabled: boolean;
  onChange: (on: boolean) => void;
}) {
  let help = permissionHelp(view);
  if (view.permission === "chats.read" && view.allowed)
    help = detail.chats_all
      ? "Its messages and titles, in all chats."
      : `Its messages and titles, in the chats of ${detail.chats_projects.length} chosen project${detail.chats_projects.length === 1 ? "" : "s"}.`;
  if (view.permission === "knowledge.search" && view.allowed)
    help = `In ${detail.knowledge_projects.length} chosen project${detail.knowledge_projects.length === 1 ? "" : "s"}.`;
  return (
    <Switch
      label={permissionLabel(view.permission)}
      description={help}
      checked={view.allowed}
      disabled={disabled}
      onCheckedChange={onChange}
    />
  );
}

const RULES: { value: "catch_up_once" | "ask" | "skip"; rule: (proposed: MissedRunRule) => MissedRunRule }[] = [
  {
    value: "catch_up_once",
    rule: (p) => (p.rule === "catch_up_once" ? p : { rule: "catch_up_once", fresh_for_secs: 6 * 3600 }),
  },
  { value: "ask", rule: () => ({ rule: "ask" }) },
  { value: "skip", rule: () => ({ rule: "skip" }) },
];

function JobRow({
  job,
  held,
  addonName,
  disabled,
  onEnabled,
  needsBudget,
  onRule,
  onAnswer,
  onHeld,
}: {
  job: AddonJob;
  held: HeldCall[];
  addonName: string;
  disabled: boolean;
  onEnabled: (on: boolean) => void;
  /** Set when the switch stayed off for want of a budget: opens the budget card. */
  needsBudget: (() => void) | null;
  onRule: (r: MissedRunRule | null) => void;
  onAnswer: (runNow: boolean) => void;
  onHeld: (h: HeldCall, approve: boolean) => void;
}) {
  const [history, setHistory] = useState(false);
  const latest = job.history[0];
  const failed = latest?.outcome === "failed" || latest?.outcome === "timed_out";
  const waiting = held.length > 0 || job.question !== null;
  const ruleId = `job-rule-${job.id}`;
  return (
    <div className="row addon-job" data-testid={`addon-job-${job.id}`}>
      <div className="row-main">
        <span className="row-title">
          {job.name}{" "}
          {waiting && (
            <Badge tone="warning" icon={<Hand {...BADGE_ICON} aria-hidden="true" />}>
              Waiting for you
            </Badge>
          )}
          {!waiting && failed && (
            <Badge tone="danger" icon={<OctagonAlert {...BADGE_ICON} aria-hidden="true" />}>
              Failed
            </Badge>
          )}
        </span>
        <span className="dn-help">{scheduleText(job.schedule)}</span>
        <span className="dn-help">
          {latest === undefined ? (job.enabled ? "Hasn't run yet" : "Off") : runText(latest)}
          {latest !== undefined && isOverBudget(latest) && (
            <>
              {" "}
              <Badge>Over budget</Badge>
            </>
          )}
        </span>
        {tokensText(job.usage) !== null && <span className="dn-help">{tokensText(job.usage)}</span>}
        <div className="addon-job-controls">
          <label className="dn-help" htmlFor={ruleId}>
            If missed
          </label>
          <Select
            id={ruleId}
            value={job.missed_rule.rule}
            placeholder={`The add-on's choice: ${ruleLabel(job.proposed_rule)}`}
            emptyText=""
            groups={[
              {
                label: "If missed",
                options: RULES.map((r) => ({ value: r.value, label: ruleLabel(r.rule(job.proposed_rule)) })),
              },
            ]}
            onValueChange={(v) => {
              const r = RULES.find((x) => x.value === v);
              onRule(r === undefined ? null : r.rule(job.proposed_rule));
            }}
          />
          {job.history.length > 0 && (
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={history}
              aria-label={`History of ${job.name}`}
              icon={
                history ? <ChevronDown {...ICON} aria-hidden="true" /> : <ChevronRight {...ICON} aria-hidden="true" />
              }
              onClick={() => setHistory((h) => !h)}
            >
              History
            </Button>
          )}
        </div>
        {history && job.usage[0] !== undefined && (
          <table className="addon-usage" aria-label={`Token use by day for ${job.name}`}>
            <caption className="dn-help">Token use by day</caption>
            <thead>
              <tr>
                <th scope="col">Day</th>
                <th scope="col">Runs</th>
                <th scope="col">Tokens</th>
              </tr>
            </thead>
            <tbody>
              {job.usage.map((d) => (
                <tr key={d.day}>
                  <th scope="row">{dayText(d.day, job.usage[0]?.day ?? d.day)}</th>
                  <td>{d.runs === 0 ? "No runs" : d.runs}</td>
                  <td>{d.tokens.toLocaleString()}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {history && (
          <ul className="addon-history">
            {job.history.map((r) => (
              <li key={r.id} className="dn-help">
                {runText(r)}
                {isOverBudget(r) && (
                  <>
                    {" "}
                    <Badge>Over budget</Badge>
                  </>
                )}
              </li>
            ))}
          </ul>
        )}
        {job.question !== null && (
          <InlineMessage
            tone="warning"
            action={
              <>
                <Button size="sm" onClick={() => onAnswer(true)}>
                  Run now
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onAnswer(false)}>
                  Skip
                </Button>
              </>
            }
          >
            {job.name} missed {job.question.missed} run{job.question.missed === 1 ? "" : "s"} while Almend was closed.
            Run it now?
          </InlineMessage>
        )}
        {held.map((h) => (
          <div key={h.id} className="approval-card" role="group" aria-labelledby={`held-${h.id}`}>
            <p className="addon-who">
              {addonName} · {job.name} wants to
            </p>
            <div className="approval-head">
              <h4 id={`held-${h.id}`}>{h.summary}</h4>
              <Badge tone="warning" icon={<ShieldAlert {...BADGE_ICON} aria-hidden="true" />}>
                Held since {timeText(h.created_at)}
              </Badge>
            </div>
            <div className="tool-label">{h.tool} will receive</div>
            <pre className="tool-args">{prettyArgs(h.arguments)}</pre>
            <div className="approval-actions">
              <Button variant="primary" onClick={() => onHeld(h, true)}>
                Allow once
              </Button>
              <Button variant="ghost" onClick={() => onHeld(h, false)}>
                Dismiss
              </Button>
            </div>
          </div>
        ))}
        {needsBudget !== null && (
          <InlineMessage
            tone="info"
            action={
              <Button size="sm" onClick={needsBudget}>
                Set budget
              </Button>
            }
          >
            Set a daily token budget before turning on a job, so background jobs can't use more than you planned.
          </InlineMessage>
        )}
      </div>
      <div className="row-actions">
        <Switch label={`Run ${job.name}`} checked={job.enabled} disabled={disabled} onCheckedChange={onEnabled} />
      </div>
    </div>
  );
}

function prettyArgs(text: string): string {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}
