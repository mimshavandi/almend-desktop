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
import { useT, type T } from "../messages/useT";
import { AddonConsent } from "./AddonConsent";
import { AddonTools } from "./AddonTools";
import { NodeAddonsCard } from "./NodeAddons";
import { ConfirmDialog } from "./ConfirmDialog";
import {
  counted,
  dayText,
  isOverBudget,
  originHelp,
  permissionHelp,
  permissionLabel,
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
  const t = useT("addons");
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
    <section className="card" aria-label={t("addons-list-label")} aria-busy={list.kind === "loading"}>
      <p className="dn-help">{t("addons-list-intro")}</p>
      {anyJobs && paused !== null && (
        <Switch
          label={t("addons-pause-label")}
          description={t("addons-pause-help")}
          checked={paused}
          onCheckedChange={(v) => {
            setPaused(v);
            api.addonsSetPaused(v).catch((e: unknown) => {
              setPaused(!v);
              toast({ tone: "error", title: t("addons-change-error", { reason: errorMessage(e) }) });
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
              {t("addons-retry")}
            </Button>
          }
        >
          {t("addons-load-error", { reason: list.message })}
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
                      : t("addons-version", { version: a.version })}
                </span>
              </div>
              <div className="row-actions">
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={t("addons-open-aria", { name: a.name })}
                  ref={(el) => {
                    if (el === null) openButtons.current.delete(a.id);
                    else openButtons.current.set(a.id, el);
                  }}
                  onClick={() => setOpen(a.id)}
                >
                  {t("addons-open")}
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
  const t = useT("addons");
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
    const tokens = view.value.tokens;
    if (tokens === null) return;
    setOn(true);
    remembered.current = tokens;
    setText((typed) => (parseTokens(typed) === tokens ? typed : tokens.toLocaleString()));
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
      setError(t("addons-budget-invalid", { min: t.num(MIN_BUDGET, { group: true }) }));
      return;
    }
    setError(null);
    if (view.kind === "ready" && view.value.tokens === n) return;
    try {
      await api.addonsSetBudget(n);
      setAnnounce(t("addons-budget-saved"));
      remembered.current = n;
      setText(n.toLocaleString());
      await reload(true);
    } catch (e) {
      toast({ tone: "error", title: t("addons-budget-save-error", { reason: errorMessage(e) }) });
    }
  };

  const toggle = async (next: boolean) => {
    setOn(next);
    setError(null);
    try {
      if (!next) {
        await api.addonsSetBudget(null);
        setAnnounce(t("addons-budget-removed"));
      } else if (remembered.current !== null) {
        await api.addonsSetBudget(remembered.current);
        setText(remembered.current.toLocaleString());
        setAnnounce(t("addons-budget-saved"));
      } else {
        requestAnimationFrame(() => field.current?.focus());
      }
      await reload(true);
    } catch (e) {
      setOn(!next);
      toast({ tone: "error", title: t("addons-change-error", { reason: errorMessage(e) }) });
    }
  };

  const b: AddonBudget | null = view.kind === "ready" ? view.value : null;
  const limit = b?.tokens ?? null;
  const reached = b !== null && limit !== null && b.used_today >= limit;
  return (
    <section className="card" aria-labelledby="addon-budget-h" data-testid="addon-budget">
      <h3 id="addon-budget-h">{t("addons-budget-title")}</h3>
      <p className="dn-help">{t("addons-budget-intro")}</p>
      {reached && b !== null && b.reached_at !== null && (
        <InlineMessage tone="warning">
          {t("addons-budget-reached", { time: timeText(b.reached_at) })}
        </InlineMessage>
      )}
      {view.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void reload()}>
              {t("addons-retry")}
            </Button>
          }
        >
          {t("addons-budget-read-error", { reason: view.message })}
        </InlineMessage>
      )}
      <Switch label={t("addons-budget-switch")} checked={on} onCheckedChange={(v) => void toggle(v)} />
      {on && (
        <TextField
          ref={field}
          label={t("addons-budget-field")}
          inputMode="numeric"
          autoComplete="off"
          value={text}
          error={error}
          help={
            b === null
              ? undefined
              : b.suggested === null
                ? t("addons-budget-help-none")
                : t("addons-budget-help-max", { tokens: t.num(b.suggested, { group: true }) })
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
              aria-label={t("addons-budget-meter")}
              aria-valuemin={0}
              aria-valuemax={limit}
              aria-valuenow={Math.min(b.used_today, limit)}
              aria-valuetext={t("addons-budget-used-of", { used: t.num(b.used_today, { group: true }), limit: t.num(limit, { group: true }) })}
            >
              <span style={{ width: `${Math.min(100, (b.used_today / limit) * 100)}%` }} />
            </div>
            <span className="dn-help">
              {t("addons-budget-used-of", { used: t.num(b.used_today, { group: true }), limit: t.num(limit, { group: true }) })}
            </span>
          </div>
        ) : (
          <span className="dn-help">{t("addons-budget-used", { used: t.num(b.used_today, { group: true }) })}</span>
        ))}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
    </section>
  );
}

function StatusBadge({ a, paused }: { a: AddonSummary; paused: boolean }) {
  const t = useT("addons");
  if (a.state === "not_running")
    return (
      <Badge tone="danger" icon={<OctagonAlert {...BADGE_ICON} aria-hidden="true" />}>
        {t("addons-status-not-running")}
      </Badge>
    );
  if (a.state === "off")
    return (
      <Badge icon={<CircleOff {...BADGE_ICON} aria-hidden="true" />}>
        {t("addons-status-off")}
      </Badge>
    );
  if (a.waiting > 0)
    return (
      <Badge tone="warning" icon={<Hand {...BADGE_ICON} aria-hidden="true" />}>
        {t("addons-status-waiting", { count: a.waiting })}
      </Badge>
    );
  if (a.needs_consent)
    return (
      <Badge tone="warning" icon={<ShieldQuestion {...BADGE_ICON} aria-hidden="true" />}>
        {t("addons-status-needs-ok")}
      </Badge>
    );
  if (a.budget_reached !== null)
    return (
      <Badge tone="warning" icon={<OctagonAlert {...BADGE_ICON} aria-hidden="true" />}>
        {t("addons-status-budget", { time: timeText(a.budget_reached) })}
      </Badge>
    );
  if (paused && a.has_jobs) return <Badge>{t("addons-status-paused")}</Badge>;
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
  const t = useT("addons");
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
      setAnnounce(on ? t("addons-job-on", { job: job.name }) : t("addons-job-off", { job: job.name }));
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
      {t("addons-back")}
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
              {t("addons-retry")}
            </Button>
          }
        >
          {t("addons-page-load-error", { reason: detail.message })}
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
          <p className="dn-help">{t("addons-version", { version: a.version })}</p>
        </div>
        {running && (
          <Switch
            label={t("addons-use", { name: a.name })}
            checked={a.state === "running"}
            onCheckedChange={(v) =>
              void act(api.addonSetEnabled(a.id, v), v ? t("addons-is-on", { name: a.name }) : t("addons-is-off", { name: a.name }))
            }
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
                {t("addons-review-ellipsis")}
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
              {t("addons-budget-change")}
            </Button>
          }
        >
          {t("addons-budget-reached-page", { time: timeText(a.budget_reached) })}
        </InlineMessage>
      )}

      {d.permissions.length > 0 && (
        <section className="card" aria-labelledby="addon-perms-h">
          <h3 id="addon-perms-h">{t("addons-perms-title")}</h3>
          {running && a.needs_consent && newPerms > 0 && (
            <InlineMessage
              tone="warning"
              action={
                <Button size="sm" onClick={() => void askConsent()}>
                  {t("addons-perms-review")}
                </Button>
              }
            >
              {d.permissions.every((p) => !p.asked)
                ? t("addons-perms-none", { name: a.name })
                : t("addons-perms-more", { version: a.version, ...counted(t, newPerms) })}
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
                      on
                        ? t("addons-perm-on", { label: permissionLabel(t, p.permission) })
                        : t("addons-perm-off", { label: permissionLabel(t, p.permission) }),
                    );
                }}
              />
              {p.permission === "tools.call" &&
                (d.origins ?? []).map((o) => (
                  <Switch
                    key={o.origin}
                    label={t("addons-origin-label", { service: o.service })}
                    description={originHelp(t, a.name, o.service, o.granted)}
                    checked={o.granted}
                    disabled={!running}
                    onCheckedChange={(on) =>
                      void act(
                        api.addonSetOriginGrant(a.id, o.origin, on),
                        on
                          ? t("addons-origin-on", { addon: a.name, service: o.service })
                          : t("addons-origin-off", { addon: a.name, service: o.service }),
                      ).then((ok) => {
                        if (ok && !on) toast({ tone: "info", title: t("addons-origin-off", { addon: a.name, service: o.service }) });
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
          <h3 id="addon-jobs-h">{t("addons-jobs-title")}</h3>
          <p className="dn-help">{t("addons-jobs-intro")}</p>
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
                void act(
                  api.addonAnswerQuestion(a.id, j.id, runNow),
                  runNow ? t("addons-job-runs-now", { job: j.name }) : t("addons-job-skipped", { job: j.name }),
                )
              }
              onHeld={(h, approve) =>
                void act(
                  api.addonAnswerHeld(h.id, approve, h.arguments_sha256),
                  approve ? t("addons-held-allowed") : t("addons-held-dismissed"),
                )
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
  const t = useT("addons");
  const help = !allowed
    ? t("addons-local-only-need")
    : on
      ? t("addons-local-only-on", { name })
      : coversBackground
        ? t("addons-local-only-both")
        : t("addons-local-only-chat");
  return (
    <Switch
      label={t("addons-local-only-label")}
      ariaLabel={t("addons-local-only-aria", { name })}
      description={help}
      checked={on}
      disabled={disabled || !allowed}
      onCheckedChange={(v) => {
        if (v) void act(api.addonSetModelsLocalOnly(id, true), t("addons-local-only-now-on", { name }));
        else onAsk();
      }}
    />
  );
}

/** The question's body: the approved text names the providers of the Chat and Background models. */
export function cloudQuestionBody(t: T, name: string, b: CloudConsentBegun): string {
  // No cloud Background model: the dialog that shipped before, word for word.
  if (b.background_provider === null) return t("addons-cloud-body-chat", { name });
  if (b.chat_provider !== null) return t("addons-cloud-body-both", { name, chat: b.chat_provider, background: b.background_provider });
  return t("addons-cloud-body-background", { name, background: b.background_provider });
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
  const t = useT("addons");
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
      title={begun?.background_provider === null ? t("addons-cloud-title-one", { name }) : t("addons-cloud-title-many", { name })}
      cancelLabel={t("addons-cloud-keep")}
      confirmLabel={begun?.background_provider === null ? t("addons-cloud-allow-one") : t("addons-cloud-allow-many")}
      busy={busy}
      error={error}
      onConfirm={() => {
        if (begun === null) return;
        setBusy(true);
        setError(null);
        void api
          .addonSetModelsLocalOnly(id, false, begun.token)
          .then(() => act(Promise.resolve(), t("addons-cloud-allowed", { name })))
          .then(onClose)
          .catch((e: unknown) => setError(errorMessage(e)))
          .finally(() => setBusy(false));
      }}
    >
      <p>{begun === null ? null : cloudQuestionBody(t, name, begun)}</p>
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
  const t = useT("addons");
  let help = permissionHelp(t, view);
  if (view.permission === "chats.read" && view.allowed)
    help = detail.chats_all
      ? t("addons-chats-all")
      : t("addons-chats-projects", counted(t, detail.chats_projects.length));
  if (view.permission === "knowledge.search" && view.allowed)
    help = t("addons-knowledge-projects", counted(t, detail.knowledge_projects.length));
  return (
    <Switch
      label={permissionLabel(t, view.permission)}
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
  const t = useT("addons");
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
              {t("addons-job-waiting")}
            </Badge>
          )}
          {!waiting && failed && (
            <Badge tone="danger" icon={<OctagonAlert {...BADGE_ICON} aria-hidden="true" />}>
              {t("addons-job-failed")}
            </Badge>
          )}
        </span>
        <span className="dn-help">{scheduleText(t, job.schedule)}</span>
        <span className="dn-help">
          {latest === undefined ? (job.enabled ? t("addons-job-never-ran") : t("addons-job-status-off")) : runText(t, latest)}
          {latest !== undefined && isOverBudget(latest) && (
            <>
              {" "}
              <Badge>{t("addons-over-budget")}</Badge>
            </>
          )}
        </span>
        {tokensText(t, job.usage) !== null && <span className="dn-help">{tokensText(t, job.usage)}</span>}
        <div className="addon-job-controls">
          <label className="dn-help" htmlFor={ruleId}>
            {t("addons-rule-label")}
          </label>
          <Select
            id={ruleId}
            value={job.missed_rule.rule}
            placeholder={t("addons-rule-choice", { rule: ruleLabel(t, job.proposed_rule) })}
            emptyText=""
            groups={[
              {
                label: t("addons-rule-label"),
                options: RULES.map((r) => ({ value: r.value, label: ruleLabel(t, r.rule(job.proposed_rule)) })),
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
              aria-label={t("addons-history-aria", { job: job.name })}
              icon={
                history ? <ChevronDown {...ICON} aria-hidden="true" /> : <ChevronRight {...ICON} aria-hidden="true" />
              }
              onClick={() => setHistory((h) => !h)}
            >
              {t("addons-history")}
            </Button>
          )}
        </div>
        {history && job.usage[0] !== undefined && (
          <table className="addon-usage" aria-label={t("addons-usage-aria", { job: job.name })}>
            <caption className="dn-help">{t("addons-usage-caption")}</caption>
            <thead>
              <tr>
                <th scope="col">{t("addons-usage-day")}</th>
                <th scope="col">{t("addons-usage-runs")}</th>
                <th scope="col">{t("addons-usage-tokens")}</th>
              </tr>
            </thead>
            <tbody>
              {job.usage.map((d) => (
                <tr key={d.day}>
                  <th scope="row">{dayText(t, d.day, job.usage[0]?.day ?? d.day)}</th>
                  <td>{d.runs === 0 ? t("addons-usage-no-runs") : d.runs}</td>
                  <td>{t.num(d.tokens, { group: true })}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {history && (
          <ul className="addon-history">
            {job.history.map((r) => (
              <li key={r.id} className="dn-help">
                {runText(t, r)}
                {isOverBudget(r) && (
                  <>
                    {" "}
                    <Badge>{t("addons-over-budget")}</Badge>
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
                  {t("addons-run-now")}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onAnswer(false)}>
                  {t("addons-skip")}
                </Button>
              </>
            }
          >
            {t("addons-question", { job: job.name, ...counted(t, job.question.missed) })}
          </InlineMessage>
        )}
        {held.map((h) => (
          <div key={h.id} className="approval-card" role="group" aria-labelledby={`held-${h.id}`}>
            <p className="addon-who">
              {t("addons-held-who", { addon: addonName, job: job.name })}
            </p>
            <div className="approval-head">
              <h4 id={`held-${h.id}`}>{h.summary}</h4>
              <Badge tone="warning" icon={<ShieldAlert {...BADGE_ICON} aria-hidden="true" />}>
                {t("addons-held-since", { time: timeText(h.created_at) })}
              </Badge>
            </div>
            <div className="tool-label">{t("addons-held-receive", { tool: h.tool })}</div>
            <pre className="tool-args">{prettyArgs(h.arguments)}</pre>
            <div className="approval-actions">
              <Button variant="primary" onClick={() => onHeld(h, true)}>
                {t("addons-held-allow")}
              </Button>
              <Button variant="ghost" onClick={() => onHeld(h, false)}>
                {t("addons-held-dismiss")}
              </Button>
            </div>
          </div>
        ))}
        {needsBudget !== null && (
          <InlineMessage
            tone="info"
            action={
              <Button size="sm" onClick={needsBudget}>
                {t("addons-job-set-budget")}
              </Button>
            }
          >
            {t("addons-job-needs-budget")}
          </InlineMessage>
        )}
      </div>
      <div className="row-actions">
        <Switch label={t("addons-job-run-switch", { job: job.name })} checked={job.enabled} disabled={disabled} onCheckedChange={onEnabled} />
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
