import { Activity, BadgeCheck, Gauge, BookMarked, Blocks, Boxes, Cpu, ExternalLink, FolderOpen, Info, KeyRound, List, ListChecks, Mic, RefreshCw, MonitorSmartphone, Plus, SlidersHorizontal, Sparkles, Trash2, Wrench } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import { AlmendLockup } from "./AlmendLogo";
import {
  DataUseBadge,
  FreePlansChooser,
  GeminiRegionRow,
  RegionFieldset,
  checkedOn,
  dataUseFor,
  presetFor,
  usePresets,
} from "./FreePlans";
import { Dialog } from "./Dialog";
import { ProviderModels } from "./ProviderModels";
import {
  errorMessage,
  type AddonViewSummary,
  type AddModelLink,
  type AppInfo,
  type KeychainStatus,
  type Region,
  type LocalDataSummary,
  type McpServerStatus,
  type ModelCatalog,
  type FreePlanPreset,
  type ProviderInfo,
  type Settings,
  type ThinkingLevel,
  type UpdateCheck,
} from "../ipc/types";
import { effectiveLevel, levelsFor, wordFor } from "../thinking";
import {
  Badge,
  Button,
  EmptyState,
  ICON,
  IconButton,
  InlineMessage,
  Select,
  Skeleton,
  Tabs,
  TextField,
  tabPanelProps,
  type TabItem,
} from "./primitives";
import { ConfirmDialog } from "./ConfirmDialog";
import { AddonsPage } from "./Addons";
import { Licences } from "./Licences";
import { ActivityLog } from "./ActivityLog";
import { AppearanceSetting } from "./AppearanceSetting";
import { PerformancePage } from "./PerformancePage";
import { AnswerLimit } from "./AnswerLimit";
import { ConnectCard } from "./Connect";
import { McpServersCard } from "./McpServers";
import { SandboxPermissionCard } from "./SandboxPermission";
import { RemoteServersCard } from "./RemoteServers";
import { SkillsCard } from "./Skills";
import { NodeSettings } from "./NodeSettings";
import { PlanSettings } from "./PlanSettings";
import { useHasPaidFeatures } from "../buildFeatures";
import { MemoryPage } from "./Memory";
import { VoicePage } from "./VoiceSettings";
import { Updates } from "./Updates";
import { StoredOnThisComputer } from "./StoredOnThisComputer";
import { LocalModelsCard, formatBytes } from "./LocalModels";
import { ContextSizeTarget } from "./ContextSize";
import { searchNote } from "./NativeSearch";
import { DATA_FILES_SENT, NODE_TEXT, NODE_TITLE, PROJECT_INSTRUCTIONS_SENT, WEB_SEARCH_SENT } from "./privacyText";
import { useToast } from "./toast";
import { useT, type T } from "../messages/useT";
import { useTourText } from "../tour/text";
import { useTour } from "../tour/TourProvider";

export type SettingsSection = "general" | "models" | "voice" | "tools" | "activity" | "performance" | "skills" | "memory" | "node" | "plan" | "addons" | "about";
export type ModelsTab = "device" | "servers" | "providers";

/** Where Settings opens: a section, and for Models which tab. Banners and hints link here. */
export interface SettingsRoute {
  section: SettingsSection;
  tab?: ModelsTab;
  /** A model whose context size field to focus (a chat's "Set context size"). */
  focus?: string;
  /** For Add-ons: the add-on whose page opens, and its setting (an add-on view's button). */
  addon?: string;
  setting?: string;
  /** For Node: the device whose Remove confirmation opens (a chat's "Remove Work laptop…"). */
  remove?: string;
}

/** Settings pages the first-run tour points at (its step ids are the section ids). */
const TOUR_SECTIONS: ReadonlySet<SettingsSection> = new Set<SettingsSection>(["tools", "skills", "memory", "node"]);

const SECTIONS: { id: SettingsSection; icon: typeof Cpu }[] = [
  { id: "general", icon: SlidersHorizontal },
  { id: "models", icon: Boxes },
  { id: "voice", icon: Mic },
  { id: "tools", icon: Wrench },
  { id: "activity", icon: ListChecks },
  { id: "performance", icon: Gauge },
  { id: "skills", icon: Sparkles },
  { id: "memory", icon: BookMarked },
  { id: "node", icon: MonitorSmartphone },
  { id: "plan", icon: BadgeCheck },
  // Only in a build with add-ons (ADR-0013); the regular build never shows it.
  { id: "addons", icon: Blocks },
  { id: "about", icon: Info },
];

/** What each page of Settings is called, in the list and as its heading. */
function sectionLabels(t: T): Record<SettingsSection, string> {
  return {
    general: t("settings-section-general"),
    models: t("settings-section-models"),
    voice: t("settings-section-voice"),
    tools: t("settings-section-tools"),
    activity: t("settings-section-activity"),
    performance: t("settings-section-performance"),
    skills: t("settings-section-skills"),
    memory: t("settings-section-memory"),
    node: t("settings-section-devices"),
    plan: t("settings-section-plan"),
    addons: t("settings-section-addons"),
    about: t("settings-section-about"),
  };
}

const MODEL_TABS: readonly ModelsTab[] = ["device", "servers", "providers"];

const ROUTE_PREF = "dn.settings";

/** The last Settings page the user had open (a per-window convenience; may be unavailable). */
export function lastSettingsRoute(): SettingsRoute {
  try {
    const v = JSON.parse(localStorage.getItem(ROUTE_PREF) ?? "null") as Partial<SettingsRoute> | null;
    const section = SECTIONS.find((x) => x.id === v?.section)?.id ?? "general";
    const tab = MODEL_TABS.find((x) => x === v?.tab);
    return tab === undefined ? { section } : { section, tab };
  } catch {
    return { section: "general" };
  }
}

function rememberRoute(r: SettingsRoute) {
  try {
    localStorage.setItem(ROUTE_PREF, JSON.stringify(r));
  } catch {
    // A convenience only: Settings still opens, on General.
  }
}

/** The privacy policy and accessibility statement on almend.ai (T-STORE-05, T-STORE-13). */
export const PRIVACY_URL = "https://almend.ai/privacy";
export const ACCESSIBILITY_URL = "https://almend.ai/accessibility";

interface Props {
  api: Api;
  info: AppInfo | null;
  route: SettingsRoute;
  onRoute: (r: SettingsRoute) => void;
  /** Keeps the shell's copy of the catalog (model badge, composer state) current. */
  onCatalog: (c: ModelCatalog) => void;
  /** MCP tool servers and their connection state. */
  servers: McpServerStatus[];
  /** An almend:// link waiting for confirmation (T-INF-12). */
  addLink?: AddModelLink | null;
  onAddLinkClosed?: () => void;
  /** A newer version the launch check found (#95), shown in About › Updates. */
  launchUpdate?: UpdateCheck | null;
  /** A model's context size was saved (a chat waiting on it offers Retry). */
  onContextSizeSaved?: (modelRef: string) => void;
  /** Add-on views placed in Settings, and how to draw one. */
  settingsViews?: AddonViewSummary[];
  renderAddonView?: (v: AddonViewSummary) => ReactNode;
  /** Bring About › Updates into view (opened from the launch notice). */
  revealUpdates?: boolean;
  /** Memory › Why › Open in chat: the chat, the message and the quote to mark. */
  onOpenMemorySource?: (chat: string, message: string, quote: string) => void;
}

type Load = { kind: "loading" } | { kind: "error"; message: string } | { kind: "ready"; catalog: ModelCatalog };

/**
 * Settings (#174): a section list on the left (a select on narrow windows) with General,
 * Models, Tools and Skills. Models has its own tabs. The open page is remembered, and
 * banners and hints elsewhere open a page directly through `route`.
 */
export function SettingsView({
  api,
  info,
  route,
  onRoute,
  onCatalog,
  servers,
  addLink = null,
  onAddLinkClosed,
  launchUpdate = null,
  revealUpdates = false,
  onContextSizeSaved,
  settingsViews,
  renderAddonView,
  onOpenMemorySource,
}: Props) {
  const contextTarget = useMemo(
    () => ({ focus: route.focus ?? null, onSaved: (m: string) => onContextSizeSaved?.(m) }),
    [route.focus, onContextSizeSaved],
  );
  const toast = useToast();
  const t = useT("settings");
  const labels = sectionLabels(t);
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  // Settings › Tools: Connect and Tool servers reload when the other changes the servers.
  const [toolsVersion, setToolsVersion] = useState(0);
  const toolsChanged = useCallback(() => setToolsVersion((v) => v + 1), []);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const navRef = useRef<HTMLUListElement>(null);
  // Add-ons: only when this build has some. A failure to ask hides the entry and says so.
  const [hasAddons, setHasAddons] = useState(false);
  useEffect(() => {
    api
      .addonsList()
      .then(async (l) => {
        // A build with none of its own still has the page when a paired Node reports some.
        const node = l.length > 0 ? true : await api.nodeAddons().then((n) => n.addons.length > 0).catch(() => false);
        setHasAddons(node);
      })
      .catch((e: unknown) => {
        setHasAddons(false);
        toast({ tone: "error", title: t("settings-addons-check-failed", { reason: errorMessage(e) }) });
      });
  }, [api, toast]);
  // Plan: only in a build with the paid features. Devices is in every build: without them it
  // says what this computer would become and how to get it.
  const paid = useHasPaidFeatures(api);
  const sections = SECTIONS.filter((x) => (x.id !== "addons" || hasAddons) && (x.id !== "plan" || paid));
  const section = sections.some((x) => x.id === route.section) ? route.section : "general";
  const tab: ModelsTab = route.tab ?? "device";
  const title = labels[section];

  useEffect(() => rememberRoute(route), [route]);

  // A new page: its heading takes focus (design-system §7), unless the user is moving
  // through the section list with the arrow keys.
  const keyNav = useRef(false);
  useEffect(() => {
    if (keyNav.current) {
      keyNav.current = false;
      return;
    }
    headingRef.current?.focus();
  }, [section]);

  const set = useCallback(
    (catalog: ModelCatalog) => {
      setLoad({ kind: "ready", catalog });
      onCatalog(catalog);
    },
    [onCatalog],
  );

  const fetch = useCallback(async () => {
    setLoad({ kind: "loading" });
    try {
      set(await api.listModels());
    } catch (e) {
      setLoad({ kind: "error", message: errorMessage(e) });
    }
  }, [api, set]);

  useEffect(() => {
    void fetch();
  }, [fetch]);
  useKeychainAnswer(api, load.kind === "ready" ? load.catalog : null, set, (message) =>
    setLoad({ kind: "error", message }),
  );

  const save = async (catalog: ModelCatalog, next: Settings) => {
    try {
      const settings = await api.updateSettings(next);
      set({ ...catalog, settings });
      toast({ tone: "success", title: t("settings-thinking-saved") });
    } catch (e) {
      toast({ tone: "error", title: t("settings-thinking-save-failed", { reason: errorMessage(e) }) });
    }
  };

  const go = (id: SettingsSection) => onRoute(id === "models" ? { section: id, tab } : { section: id });

  // Up/Down (and Home/End) move between sections and open them; Tab leaves the list.
  const onNavKey = (e: KeyboardEvent<HTMLUListElement>) => {
    const i = sections.findIndex((x) => x.id === section);
    const to =
      e.key === "ArrowDown" ? Math.min(i + 1, sections.length - 1)
      : e.key === "ArrowUp" ? Math.max(i - 1, 0)
      : e.key === "Home" ? 0
      : e.key === "End" ? sections.length - 1
      : null;
    if (to === null) return;
    e.preventDefault();
    const next = sections[to];
    if (next === undefined || next.id === section) return;
    keyNav.current = true;
    go(next.id);
    requestAnimationFrame(() =>
      navRef.current?.querySelector<HTMLButtonElement>(`[data-section="${next.id}"]`)?.focus(),
    );
  };

  const catalogState = (
    <>
      {load.kind === "loading" && (
        <div className="card" aria-busy="true" aria-label={t("settings-models-loading")}>
          <Skeleton width="30%" />
          <Skeleton kind="block" />
          <Skeleton kind="block" />
        </div>
      )}
      {load.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void fetch()}>
              {t("settings-retry")}
            </Button>
          }
        >
          {t("settings-models-load-failed", { reason: load.message })}
        </InlineMessage>
      )}
    </>
  );

  return (
    <ContextSizeTarget.Provider value={contextTarget}>
    <section className="settings" aria-labelledby="settings-h">
      <div className="settings-layout">
        <nav className="settings-nav" aria-label={t("settings-nav-label")}>
          <ul ref={navRef} onKeyDown={onNavKey}>
            {sections.map(({ id, icon: Icon }) => (
              <li key={id}>
                <button
                  type="button"
                  className={id === section ? "nav active" : "nav"}
                  aria-current={id === section ? "page" : undefined}
                  data-section={id}
                  data-testid={`settings-nav-${id}`}
                  {...(TOUR_SECTIONS.has(id) ? { "data-tour": id } : {})}
                  tabIndex={id === section ? 0 : -1}
                  onClick={() => go(id)}
                >
                  <Icon {...ICON} aria-hidden="true" />
                  {labels[id]}
                </button>
              </li>
            ))}
          </ul>
        </nav>
        <div className={`settings-column${section === "activity" ? " wide" : ""}`}>
          {/* Narrow windows: the section list becomes this select (CSS shows one of the two). */}
          <div className="settings-select">
            <label htmlFor="settings-section" className="dn-visually-hidden">
              {t("settings-section-select-label")}
            </label>
            <select
              id="settings-section"
              className="dn-select dn-native-select"
              value={section}
              onChange={(e) => go(e.target.value as SettingsSection)}
            >
              {sections.map((x) => (
                <option key={x.id} value={x.id}>
                  {labels[x.id]}
                </option>
              ))}
            </select>
          </div>
          <h1 id="settings-h" ref={headingRef} tabIndex={-1}>
            {title}
          </h1>

          {section === "about" && (
            <AboutPage api={api} info={info} launchUpdate={launchUpdate} revealUpdates={revealUpdates} />
          )}

          {section === "general" && (
            <GeneralPage api={api} info={info} />
          )}

          {section === "models" && (
            <>
              {catalogState}
              {load.kind === "ready" && (
                <ModelsPage
                  api={api}
                  info={info}
                  catalog={load.catalog}
                  tab={tab}
                  onTab={(to) => onRoute({ section: "models", tab: to })}
                  onCatalog={set}
                  onSave={(next) => void save(load.catalog, next)}
                  addLink={addLink}
                  {...(onAddLinkClosed !== undefined ? { onAddLinkClosed } : {})}
                />
              )}
            </>
          )}

          {section === "tools" && (
            <>
              <ConnectCard api={api} live={servers} version={toolsVersion} onChanged={toolsChanged} />
              <McpServersCard api={api} live={servers} version={toolsVersion} onChanged={toolsChanged} />
              <SandboxPermissionCard api={api} onChanged={toolsChanged} />
            </>
          )}

          {section === "performance" && <PerformancePage api={api} />}

          {section === "skills" && <SkillsCard api={api} />}

          {section === "voice" && <VoicePage api={api} />}
          {section === "activity" && <ActivityLog api={api} />}

          {section === "memory" && <MemoryPage api={api} onOpenSource={onOpenMemorySource} />}

          {section === "node" && (
            <NodeSettings
              key={route.remove ?? ""}
              api={api}
              remove={route.remove}
              onOpenPlan={paid ? () => onRoute({ section: "plan" }) : undefined}
            />
          )}
          {section === "plan" && <PlanSettings api={api} />}
          {section === "addons" && <AddonsPage
              key={route.addon ?? ""}
              api={api}
              open={route.addon}
              settingsViews={settingsViews}
              renderView={renderAddonView}
            />}
        </div>
      </div>
    </section>
    </ContextSizeTarget.Provider>
  );
}

function ModelsPage({
  api,
  info,
  catalog,
  tab,
  onTab,
  onCatalog,
  onSave,
  addLink,
  onAddLinkClosed,
}: {
  addLink: AddModelLink | null;
  onAddLinkClosed?: () => void;
  api: Api;
  info: AppInfo | null;
  catalog: ModelCatalog;
  tab: ModelsTab;
  onTab: (t: ModelsTab) => void;
  onCatalog: (c: ModelCatalog) => void;
  onSave: (s: Settings) => void;
}) {
  const s = catalog.settings;
  const t = useT("settings");
  // A download finished: pickers and the composer should see the new model.
  const toast = useToast();
  const refreshCatalog = useCallback(() => {
    void api
      .listModels()
      .then(onCatalog)
      // Say so: the pickers would otherwise miss the model that just finished (#141).
      .catch((e: unknown) =>
        toast({ tone: "error", title: t("settings-refresh-failed", { reason: errorMessage(e) }) }),
      );
  }, [api, onCatalog, toast, t]);
  // An almend:// add-model link opens On this device, where the add panel is.
  const shown: ModelsTab = addLink !== null ? "device" : tab;
  const tabs: TabItem<ModelsTab>[] = [
    { id: "device", label: t("settings-tab-device") },
    { id: "servers", label: t("settings-tab-servers") },
    { id: "providers", label: t("settings-tab-providers") },
  ];
  return (
    <>
      <ThinkingDefaultRow
        catalog={catalog}
        onChange={(level) => {
          const next = { ...s };
          if (level === null) delete next.default_thinking;
          else next.default_thinking = level;
          onSave(next);
        }}
      />

      <Tabs label={t("settings-tabs-label")} idBase="models" items={tabs} value={shown} onChange={onTab} />
      <div {...tabPanelProps("models", shown)}>
        {shown === "device" && (
          <>
            <LocalModelsCard
              api={api}
              initial={catalog.local_models}
              compute={catalog.compute}
              onReady={refreshCatalog}
              link={addLink}
              {...(onAddLinkClosed !== undefined ? { onLinkClosed: onAddLinkClosed } : {})}
            />
            {info?.models_dir != null && (
              <p className="dn-help settings-note">{t("settings-models-folder", { folder: info.models_dir })}</p>
            )}
            {info?.dev_fake_model === true && (
              <section className="card" aria-labelledby="dev-h">
                <h2 id="dev-h">{t("settings-dev-title")}</h2>
                <div className="row">
                  <div className="row-main">
                    <span className="row-title">{t("settings-dev-model")}</span>
                    <span className="dn-help">{t("settings-dev-model-help")}</span>
                  </div>
                  <Badge tone="local" icon={<Cpu size={12} strokeWidth={1.5} aria-hidden="true" />}>
                    {t("settings-dev-ready")}
                  </Badge>
                </div>
              </section>
            )}
          </>
        )}
        {shown !== "device" && <KeychainNotice api={api} status={catalog.keychain} onCatalog={onCatalog} />}
        {shown === "servers" && <RemoteServersCard api={api} catalog={catalog} onCatalog={onCatalog} />}
        {shown === "providers" && <ProvidersCard api={api} catalog={catalog} onCatalog={onCatalog} />}
      </div>
    </>
  );
}

/**
 * The catalog came back before the keychain answered (#200): wait for its answer, however long
 * the user takes with an unlock prompt, and hand it on. The backend runs one check at a time, so
 * every caller gets the same answer from one prompt.
 */
export function useKeychainAnswer(
  api: Api,
  catalog: ModelCatalog | null,
  onAnswer: (c: ModelCatalog) => void,
  onError: (message: string) => void,
) {
  const checking = catalog?.keychain.state === "checking";
  const handlers = useRef({ onAnswer, onError });
  handlers.current = { onAnswer, onError };
  useEffect(() => {
    if (!checking) return;
    let live = true;
    api
      .checkKeys()
      .then((c) => {
        if (live) handlers.current.onAnswer(c);
      })
      .catch((e: unknown) => {
        if (live) handlers.current.onError(errorMessage(e));
      });
    return () => {
      live = false;
    };
  }, [api, checking]);
}

/** After this long without an answer, "checking" becomes "locked or not answering". */
export const KEYCHAIN_SLOW_MS = 8000;

/**
 * The system keychain didn't answer or failed (#200): say why and what to do, instead of showing
 * "no key". While it is still being checked (an unlock prompt may be open), say so; after
 * {@link KEYCHAIN_SLOW_MS} say it is locked or not answering. The check itself is never cut short.
 */
export function KeychainNotice({
  api,
  status,
  onCatalog,
}: {
  api: Api;
  status: KeychainStatus;
  onCatalog: (c: ModelCatalog) => void;
}) {
  const t = useT("settings");
  const [slow, setSlow] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setSlow(false);
    if (status.state !== "checking") return;
    const timer = setTimeout(() => setSlow(true), KEYCHAIN_SLOW_MS);
    return () => clearTimeout(timer);
  }, [status.state]);
  if (status.state === "ok") return null;
  if (status.state === "checking" && !slow) {
    return <InlineMessage tone="info">{t("settings-keychain-checking")}</InlineMessage>;
  }
  const retry = async () => {
    setBusy(true);
    setError(null);
    try {
      onCatalog(await api.checkKeys());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const message = status.state === "checking" ? t("settings-keychain-slow") : status.message;
  return (
    <InlineMessage
      tone="warning"
      action={
        <Button size="sm" variant="secondary" loading={busy} onClick={() => void retry()}>
          {t("settings-retry")}
        </Button>
      }
    >
      {error === null ? message : t("settings-keychain-with-reason", { message, reason: error })}
    </InlineMessage>
  );
}

/**
 * The thinking level a new chat starts with (#1548). It lists the levels the New chats model has;
 * a model without any has no row. A chat on another model keeps Auto if that model lacks the level.
 */
function ThinkingDefaultRow({
  catalog,
  onChange,
}: {
  catalog: ModelCatalog;
  onChange: (level: ThinkingLevel | null) => void;
}) {
  const t = useT("settings");
  const levels = levelsFor(catalog, catalog.settings.slots["chat"] ?? null);
  if (levels.length === 0) return null;
  const current = effectiveLevel(catalog.settings.default_thinking ?? null, null, levels);
  return (
    <section className="card" aria-labelledby="slots-h">
      <h2 id="slots-h">{t("settings-new-chats-title")}</h2>
      <div className="row">
      <div className="row-main">
        <label htmlFor="thinking-default" className="row-title">
          {t("settings-thinking-label")}
        </label>
        <span id="thinking-default-d" className="dn-help">
          {t("settings-thinking-help")}
        </span>
      </div>
      <Select
        id="thinking-default"
        value={current ?? ""}
        groups={[{ label: "", options: levels.map((l) => ({ value: l, label: wordFor(l, levels) })) }]}
        placeholder={t("settings-thinking-auto")}
        emptyText=""
        aria-describedby="thinking-default-d"
        onValueChange={(v) => onChange(v === "" ? null : (v as ThinkingLevel))}
      />
      </div>
    </section>
  );
}

/** The key badge in a provider's row. */
function KeyBadge({ state }: { state: ProviderInfo["key"] }) {
  const t = useT("settings");
  if (state === "saved") return <Badge tone="success">{t("settings-key-saved-badge")}</Badge>;
  if (state === "none") return <Badge tone="neutral">{t("settings-key-none-badge")}</Badge>;
  return (
    <span title={t("settings-key-unknown-hint")}>
      <Badge tone="warning">{t("settings-key-unknown-badge")}</Badge>
    </span>
  );
}

/**
 * Settings › Models › Providers (design "ProvidersList"): one compact list of providers and
 * keys. Each row has icons to set or replace the key, test it, see its models, read what the
 * provider does with your data and its terms, and remove the key (with Undo). Adding from a
 * free plan, the key, the models and the terms each open in a dialog. A key lives only in the
 * key dialog's form while it is typed; it goes to the keychain and the form is gone on close.
 */
export function ProvidersCard({
  api,
  catalog,
  onCatalog,
}: {
  api: Api;
  catalog: ModelCatalog;
  onCatalog: (c: ModelCatalog) => void;
}) {
  const toast = useToast();
  const t = useT("settings");
  const [presets, setPresets] = useState<FreePlanPreset[] | null>(null);
  const [presetsFailed, setPresetsFailed] = useState<string | null>(null);
  useEffect(() => {
    api.freePlanPresets().then(setPresets, (e: unknown) => setPresetsFailed(errorMessage(e)));
  }, [api]);
  const [adding, setAdding] = useState(false);
  // While a key is being saved its dialog stays open, so a failure is never lost.
  const [saving, setSaving] = useState(false);
  const [dialog, setDialog] = useState<{ kind: "key" | "models" | "terms"; id: string } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const addRef = useRef<HTMLButtonElement>(null);
  const returnTo = useRef<HTMLElement | null>(null);
  const open = (kind: "key" | "models" | "terms", id: string, el: HTMLElement) => {
    returnTo.current = el;
    setDialog({ kind, id });
  };
  const shown = dialog === null ? null : (catalog.providers.find((p) => p.id === dialog.id) ?? null);
  useEffect(() => {
    if (dialog !== null && shown === null) setDialog(null);
  }, [dialog, shown]);

  const test = async (p: ProviderInfo) => {
    setBusy(`test:${p.id}`);
    try {
      const n = await api.checkProviderKey(p.id);
      toast({ tone: "success", title: t("settings-key-test-ok", { name: p.name, count: n, shown: t.num(n) }) });
    } catch (e) {
      toast({ tone: "error", title: t("settings-provider-failed", { name: p.name, reason: errorMessage(e) }) });
    } finally {
      setBusy(null);
    }
  };

  const refresh = async (p: ProviderInfo) => {
    setBusy(`refresh:${p.id}`);
    try {
      const c = await api.refreshProviderModels(p.id);
      onCatalog(c);
      const failed = c.providers.find((x) => x.id === p.id)?.models_error ?? null;
      if (failed === null) toast({ tone: "success", title: t("settings-models-up-to-date", { name: p.name }) });
    } catch (e) {
      toast({ tone: "error", title: t("settings-provider-failed", { name: p.name, reason: errorMessage(e) }) });
    } finally {
      setBusy(null);
    }
  };

  const removeKey = async (p: ProviderInfo) => {
    setBusy(`remove:${p.id}`);
    try {
      onCatalog(await api.deleteProviderKey(p.id));
      toast({
        tone: "info",
        title: t("settings-key-removed", { name: p.name }),
        duration: 10_000,
        action: {
          label: t("settings-key-undo"),
          onAction: () => {
            void api
              .restoreProviderKey(p.id)
              .then((c) => {
                onCatalog(c);
                toast({ tone: "success", title: t("settings-key-restored", { name: p.name }) });
              })
              .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
          },
        },
      });
    } catch (e) {
      toast({ tone: "error", title: t("settings-key-remove-failed", { reason: errorMessage(e) }) });
    } finally {
      setBusy(null);
    }
  };

  const addButton = (
    <Button
      ref={addRef}
      variant="primary"
      icon={<Plus {...ICON} aria-hidden="true" />}
      data-testid="add-provider"
      onClick={() => setAdding(true)}
    >
      {t("settings-add-provider")}
    </Button>
  );

  return (
    <section className="card" aria-labelledby="keys-h" data-testid="providers">
      <div className="card-head">
        <h2 id="keys-h">{t("settings-providers-title")}</h2>
        {catalog.providers.length > 0 && addButton}
      </div>
      <p className="dn-help">{t("settings-providers-intro", { store: catalog.key_store, search: WEB_SEARCH_SENT })}</p>
      {presetsFailed !== null && (
        <InlineMessage tone="error">{t("settings-presets-failed", { reason: presetsFailed })}</InlineMessage>
      )}
      {catalog.providers.length === 0 ? (
        <EmptyState title={t("settings-providers-empty-title")} action={addButton}>
          {t("settings-providers-empty-text")}
        </EmptyState>
      ) : (
        <ul className="compact-list">
          {catalog.providers.map((p) => {
            const models = catalog.models.filter((m) => m.model_ref.startsWith(`byok:${p.id}:`)).length;
            const preset = presetFor(presets, p.id);
            const use = preset === null ? null : dataUseFor(preset, catalog.settings.gemini_region);
            return (
              <li key={p.id} className="compact-item" data-testid="provider">
                <div className="row-main">
                  <span className="row-title">
                    {p.name} <KeyBadge state={p.key} />
                  </span>
                  <span className="dn-help">
                    {preset !== null
                      ? t("settings-provider-free-models", { count: models, shown: t.num(models) })
                      : t("settings-provider-models", { count: models, shown: t.num(models) })}
                  </span>
                  {use !== null && (
                    <span className="free-plan-data">
                      <DataUseBadge use={use} />
                      <span className="dn-help">{use.detail}</span>
                    </span>
                  )}
                  {p.key === "saved" && p.models_error !== null && (
                    <InlineMessage
                      tone="error"
                      action={
                        <Button
                          size="sm"
                          aria-busy={busy === `refresh:${p.id}`}
                          onClick={() => {
                            if (busy === null) void refresh(p);
                          }}
                        >
                          {t("settings-retry")}
                        </Button>
                      }
                    >
                      {p.models_error}
                    </InlineMessage>
                  )}
                  {p.models_listing && (
                    <span className="dn-help" role="status">
                      {t("settings-provider-listing", { name: p.name })}
                    </span>
                  )}
                </div>
                <div className="compact-icons">
                  <IconButton
                    size="sm"
                    label={p.key === "saved" ? t("settings-key-replace", { name: p.name }) : t("settings-key-set", { name: p.name })}
                    onClick={(e) => open("key", p.id, e.currentTarget)}
                  >
                    <KeyRound {...ICON} aria-hidden="true" />
                  </IconButton>
                  {p.key === "saved" && (
                    <IconButton
                      size="sm"
                      label={t("settings-key-test", { name: p.name })}
                      aria-busy={busy === `test:${p.id}`}
                      onClick={() => {
                        if (busy === null) void test(p);
                      }}
                    >
                      <Activity {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {p.key === "saved" && (
                    <IconButton
                      size="sm"
                      label={t("settings-models-refresh", { name: p.name })}
                      aria-busy={busy === `refresh:${p.id}`}
                      onClick={() => {
                        if (busy === null) void refresh(p);
                      }}
                    >
                      <RefreshCw {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {models > 0 && (
                    <IconButton size="sm" label={t("settings-models-of", { name: p.name })} onClick={(e) => open("models", p.id, e.currentTarget)}>
                      <List {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {(preset !== null || p.terms_url !== undefined) && (
                    <IconButton
                      size="sm"
                      label={t("settings-terms-of", { name: p.name })}
                      onClick={(e) => open("terms", p.id, e.currentTarget)}
                    >
                      <Info {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {p.key === "saved" && (
                    <IconButton
                      size="sm"
                      label={t("settings-key-remove", { name: p.name })}
                      aria-busy={busy === `remove:${p.id}`}
                      onClick={() => {
                        if (busy === null) void removeKey(p);
                      }}
                    >
                      <Trash2 {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
      <Dialog
        open={adding}
        onOpenChange={(o) => {
          if (o || !saving) setAdding(o);
        }}
        title={t("settings-add-provider")}
        description={t("settings-add-provider-description")}
        returnFocusTo={addRef}
        testId="add-provider-dialog"
      >
        <FreePlansChooser api={api} catalog={catalog} onCatalog={onCatalog} onBusy={setSaving} />
      </Dialog>
      {shown !== null && dialog !== null && (
        <Dialog
          open
          onOpenChange={(o) => {
            if (!o && !saving) setDialog(null);
          }}
          title={
            dialog.kind === "key"
              ? shown.key === "saved"
                ? t("settings-key-replace", { name: shown.name })
                : t("settings-key-set", { name: shown.name })
              : dialog.kind === "models"
                ? t("settings-models-of", { name: shown.name })
                : t("settings-terms-title", { name: shown.name })
          }
          size={dialog.kind === "models" ? "large" : "medium"}
          returnFocusTo={returnTo}
          testId={`provider-${dialog.kind}-dialog`}
        >
          {dialog.kind === "key" && (
            <ProviderRow
              api={api}
              catalog={catalog}
              provider={shown}
              onCatalog={onCatalog}
              onBusy={setSaving}
              onSaved={() => setDialog(null)}
            />
          )}
          {dialog.kind === "models" && (
            <ProviderModels api={api} catalog={catalog} provider={shown} onCatalog={onCatalog} searchNote={searchNote(shown)} />
          )}
          {dialog.kind === "terms" && <ProviderTerms api={api} catalog={catalog} provider={shown} onCatalog={onCatalog} />}
        </Dialog>
      )}
    </section>
  );
}

/** What a provider does with what you send (its free plan's terms, as checked), and its terms. */
function ProviderTerms({
  api,
  catalog,
  provider: p,
  onCatalog,
}: {
  api: Api;
  catalog: ModelCatalog;
  provider: ProviderInfo;
  onCatalog: (c: ModelCatalog) => void;
}) {
  const t = useT("settings");
  const presets = usePresets(api);
  const preset = presetFor(presets, p.id);
  const use = preset === null ? null : dataUseFor(preset, catalog.settings.gemini_region);
  return (
    <>
      {preset !== null && (
        <>
          <span className="free-plan-data">
            {use !== null ? (
              <>
                <DataUseBadge use={use} />
                <span className="dn-help">{use.detail}</span>
              </>
            ) : (
              <>
                <Badge tone="neutral">{t("settings-terms-region-badge")}</Badge>
                <span className="dn-help">{t("settings-terms-region-detail")}</span>
              </>
            )}
          </span>
          <p className="dn-help">
            {preset.summary} {preset.limits}
          </p>
          <span className="dn-help free-plan-checked">{t("settings-terms-checked", { date: checkedOn(preset.checked) })}</span>
        </>
      )}
      {p.id === "gemini" && <GeminiRegionRow api={api} catalog={catalog} onCatalog={onCatalog} />}
      <div className="mcp-form-actions">
        {(preset?.data_use_source ?? p.terms_url) !== undefined && (
          <Button
            variant="ghost"
            aria-label={t("settings-terms-link-label", { name: p.name })}
            icon={<ExternalLink {...ICON} aria-hidden="true" />}
            onClick={() => void api.openLink((preset?.data_use_source ?? p.terms_url) as string).catch(() => undefined)}
          >
            {t("settings-terms-link")}
          </Button>
        )}
      </div>
    </>
  );
}

export function ProviderRow({
  api,
  catalog,
  provider,
  onCatalog,
  onSaved,
  onBusy,
}: {
  api: Api;
  catalog: ModelCatalog;
  provider: ProviderInfo;
  onCatalog: (c: ModelCatalog) => void;
  /** After the key is saved (the key dialog closes). */
  onSaved?: () => void;
  /** While the key is being saved (its dialog then stays open). */
  onBusy?: (busy: boolean) => void;
}) {
  const toast = useToast();
  const t = useT("settings");
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Gemini: the same region question and warning as its free-plan setup (#854), so the
  // warning can't be skipped by pasting the key here.
  const presets = usePresets(api);
  const regionPreset = provider.id === "gemini" ? (presets?.find((x) => x.data_use.by === "region") ?? null) : null;
  const [region, setRegion] = useState<Region | undefined>(catalog.settings.gemini_region);
  const [confirming, setConfirming] = useState(false);
  const use = regionPreset === null ? null : dataUseFor(regionPreset, region);

  const saveKey = async () => {
    if (key.trim() === "") {
      setError(t("settings-key-paste-first"));
      return;
    }
    if (regionPreset !== null && region === undefined) {
      setError(t("settings-key-say-region"));
      return;
    }
    if (use?.tone === "warning" && !confirming) {
      setConfirming(true);
      return;
    }
    setBusy(true);
    onBusy?.(true);
    setError(null);
    try {
      if (regionPreset !== null && region !== undefined) onCatalog(await api.setGeminiRegion(region));
      onCatalog(await api.setProviderKey(provider.id, key));
      setConfirming(false);
      setKey("");
      toast({ tone: "success", title: t("settings-key-saved", { name: provider.name }) });
      onBusy?.(false);
      onSaved?.();
    } catch (e) {
      setConfirming(false);
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      onBusy?.(false);
    }
  };

  return (
    <form
      className="row row-form"
      aria-label={t("settings-key-form-label", { name: provider.name })}
      onSubmit={(e) => {
        e.preventDefault();
        void saveKey();
      }}
    >
      <TextField
        className="row-main"
        label={provider.name}
        type="password"
        autoComplete="off"
        spellCheck={false}
        placeholder={provider.key === "saved" ? t("settings-key-placeholder-replace") : t("settings-key-placeholder-new")}
        value={key}
        error={error}
        help={
          provider.key === "saved"
            ? t("settings-key-help-saved")
            : provider.key === "none"
              ? t("settings-key-help-none")
              : t("settings-key-help-unknown")
        }
        onChange={(e) => {
          setKey(e.target.value);
          setConfirming(false);
          if (error !== null) setError(null);
        }}
      />
      <div className="row-actions">
        <Button
          type="submit"
          variant="secondary"
          loading={busy}
          icon={<KeyRound {...ICON} aria-hidden="true" />}
        >
          {confirming ? t("settings-key-use-anyway") : t("settings-key-save")}
        </Button>
        {confirming && (
          <Button variant="ghost" onClick={() => setConfirming(false)}>
            {t("settings-key-back")}
          </Button>
        )}
      </div>
      {regionPreset !== null && key !== "" && (
        <RegionFieldset
          region={region}
          use={use}
          onChange={(r) => {
            setRegion(r);
            setConfirming(false);
            if (error !== null) setError(null);
          }}
        />
      )}
      {confirming && use !== null && <InlineMessage tone="warning">{use.detail}</InlineMessage>}
    </form>
  );
}

/** The line under the version: the kind of build, and the commit it was made from. */
function buildLine(t: T, channel: string | null | undefined, commit: string | null | undefined): string {
  if (channel === "preview") return commit ? t("settings-about-preview-commit", { commit }) : t("settings-about-preview");
  if (channel) return commit ? t("settings-about-channel-commit", { channel, commit }) : channel;
  return commit ? t("settings-about-commit", { commit }) : "";
}

/** What this build is, how it updates, and where the data goes (moved out of General). */
function AboutPage({
  api,
  info,
  launchUpdate,
  revealUpdates,
}: {
  api: Api;
  info: AppInfo | null;
  launchUpdate: UpdateCheck | null;
  revealUpdates: boolean;
}) {
  const toast = useToast();
  const t = useT("settings");
  const tour = useTour();
  const tourText = useTourText();
  const [waiting, setWaiting] = useState(0);
  const reportProblem = async () => {
    try {
      await api.reportProblem("problem");
      toast({ tone: "info", title: t("settings-help-report-opened") });
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  const openLogFolder = async () => {
    try {
      await api.openLogFolder();
    } catch (e) {
      toast({ tone: "error", title: t("settings-help-log-failed", { reason: errorMessage(e) }) });
    }
  };

  // Through the same native "Open link?" confirm as links in answers (`open_link`).
  const openPage = async (url: string) => {
    try {
      await api.openLink(url);
    } catch (e) {
      toast({ tone: "error", title: t("settings-help-open-failed", { reason: errorMessage(e) }) });
    }
  };

  // Calls waiting for the person's answer (the Activity list says which).
  useEffect(() => {
    let live = true;
    api
      .listActivity({ who_kind: null, outcome: null, text: null, before_id: null })
      .then((v) => live && setWaiting(v.waiting))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [api]);
  return (
    <>
      <section className="card" aria-labelledby="about-h">
        <h2 id="about-h">{t("settings-about-version-title")}</h2>
        <div className="row">
          <div className="row-main">
            <span className="row-title about-brand">
              <AlmendLockup height="var(--dn-space-6)" />
              <span>{t("settings-about-desktop", { version: info?.version ?? "" })}</span>
            </span>
            {(info?.channel != null || info?.commit != null) && (
              <span className="dn-help">{buildLine(t, info.channel, info.commit)}</span>
            )}
            <span className="dn-help">{t("settings-about-answers")}</span>
          </div>
        </div>
        {info !== null && (
          <Updates api={api} mode={info.updates} initial={launchUpdate} reveal={revealUpdates} />
        )}
      </section>

      <section className="card" aria-labelledby="privacy-h">
        <h2 id="privacy-h">
          {t("settings-privacy-title")}
          {waiting > 0 && (
            <>
              {" "}
              <Badge tone="warning">
                <span aria-hidden="true">{waiting}</span>
                <span className="dn-visually-hidden">
                  {t("settings-privacy-waiting", { count: waiting, shown: t.num(waiting) })}
                </span>
              </Badge>
            </>
          )}
        </h2>
        <p className="dn-help">{t("settings-privacy-no-data")}</p>
        <h3 id="data-flow-h" className="card-subhead">
          {t("settings-data-title")}
        </h3>
        <ul className="data-flow" aria-labelledby="data-flow-h">
          <li>
            <span className="row-title">{t("settings-data-local-title")}</span>
            <span className="dn-help">
              {info?.data_dir != null
                ? t("settings-data-local-in-folder", { folder: info.data_dir })
                : t("settings-data-local-no-folder")}
            </span>
          </li>
          <li>
            <span className="row-title">{t("settings-data-providers-title")}</span>
            <span className="dn-help">
              {t("settings-data-providers-text", {
                details: `${PROJECT_INSTRUCTIONS_SENT} ${DATA_FILES_SENT} ${WEB_SEARCH_SENT}`,
              })}
            </span>
          </li>
          <li>
            <span className="row-title">{t("settings-data-hf-title")}</span>
            <span className="dn-help">{t("settings-data-hf-text")}</span>
          </li>
          <li>
            <span className="row-title">{NODE_TITLE}</span>
            <span className="dn-help">{NODE_TEXT}</span>
          </li>
          <li>
            <span className="row-title">{t("settings-data-tools-title")}</span>
            <span className="dn-help">{t("settings-data-tools-text")}</span>
          </li>
          {info?.updates === "self_update" && (
            <li>
              <span className="row-title">{t("settings-data-github-title")}</span>
              <span className="dn-help">{t("settings-data-github-text")}</span>
            </li>
          )}
        </ul>
      </section>

      <section className="card" aria-labelledby="help-h">
        <h2 id="help-h">{t("settings-help-title")}</h2>
        <ul className="link-list">
          {tour !== null && tour.tour !== null && (
            <li>
              <Button onClick={tour.replay} data-testid="tour-replay" lang={tourText.lang} dir={tourText.dir}>
                {tour.tour.status === "new" ? tourText.t.settings.take : tourText.t.settings.replay}
              </Button>
              <span className="dn-help" lang={tourText.lang} dir={tourText.dir}>
                {tourText.t.settings.about}
              </span>
            </li>
          )}
          <li>
            <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={() => void reportProblem()}>
              {t("settings-help-report")}
            </Button>
            <span className="dn-help">{t("settings-help-report-text")}</span>
          </li>
          <li>
            <Button icon={<FolderOpen {...ICON} aria-hidden="true" />} onClick={() => void openLogFolder()}>
              {t("settings-help-log")}
            </Button>
            <span className="dn-help">{t("settings-help-log-text")}</span>
          </li>
          <li>
            <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={() => void openPage(PRIVACY_URL)}>
              {t("settings-help-privacy")}
            </Button>
            <span className="dn-help">{t("settings-help-privacy-text")}</span>
          </li>
          <li>
            <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={() => void openPage(ACCESSIBILITY_URL)}>
              {t("settings-help-accessibility")}
            </Button>
            <span className="dn-help">{t("settings-help-accessibility-text")}</span>
          </li>
        </ul>
        <p className="dn-help">{t("settings-help-asks")}</p>
        <Licences />
      </section>
    </>
  );
}

/** Stands where the name of the command-line tool goes in a message, so it can be set in its own element. */
const TOOL_HERE = "";

function GeneralPage({ api, info }: { api: Api; info: AppInfo | null }) {
  const toast = useToast();
  const t = useT("settings");
  const [confirming, setConfirming] = useState(false);
  const [summary, setSummary] = useState<LocalDataSummary | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  const openConfirm = async () => {
    setDeleteError(null);
    setSummary(null);
    setConfirming(true);
    try {
      setSummary(await api.localDataSummary());
    } catch (e) {
      setDeleteError(t("settings-delete-check-failed", { reason: errorMessage(e) }));
    }
  };

  const deleteAll = async () => {
    setDeleting(true);
    setDeleteError(null);
    try {
      await api.deleteAllLocalData();
      if (summary?.encrypted === true) {
        // The app restarts to finish deleting: the dialog stays as it is, busy, until it does.
        return;
      }
      setConfirming(false);
      setDeleting(false);
      toast({ tone: "success", title: t("settings-delete-done") });
      // Start over with an empty app (also drops anything the window kept in memory).
      window.setTimeout(() => window.location.reload(), 600);
    } catch (e) {
      setDeleteError(errorMessage(e));
      setDeleting(false);
    }
  };

  const dataDir = summary?.data_dir ?? info?.data_dir ?? null;
  const modelsDir = summary?.models_dir ?? info?.models_dir ?? null;

  // The items of the list, each a whole message; a folder that isn't known is left out of its sentence.
  const where = (dir: string | null) => ({ place: dir === null ? "none" : "folder", folder: dir ?? "" });
  const encrypted = summary?.encrypted === true ? "yes" : "no";
  const database =
    summary === null
      ? t("settings-delete-database-uncounted", where(dataDir))
      : t("settings-delete-database-counted", {
          ...where(dataDir),
          chats: summary.conversations,
          chatsShown: t.num(summary.conversations),
          artifacts: summary.artifacts,
          artifactsShown: t.num(summary.artifacts),
        });
  const projects =
    summary === null
      ? t("settings-delete-projects-uncounted")
      : t("settings-delete-projects-counted", { count: summary.projects, shown: t.num(summary.projects) });
  const [modelsBefore, modelsAfter] = (
    summary === null
      ? t("settings-delete-models-unknown", { ...where(modelsDir), tool: TOOL_HERE })
      : summary.models_bytes > 0
        ? t("settings-delete-models-size", { ...where(modelsDir), size: formatBytes(summary.models_bytes), tool: TOOL_HERE })
        : t("settings-delete-models-none", { ...where(modelsDir), tool: TOOL_HERE })
  ).split(TOOL_HERE);
  const keys =
    summary === null
      ? t("settings-delete-keys-unknown")
      : summary.keychain.entries.length > 0
        ? t("settings-delete-keys-listed", { encrypted, keys: summary.keychain.entries.join(", ") })
        : summary.keychain.problem === null
          ? t("settings-delete-keys-none", { encrypted })
          : t("settings-delete-keys-unlisted", { encrypted });

  return (
    <>
      <AppearanceSetting />
      <AnswerLimit api={api} />
      <StoredOnThisComputer api={api} />

      <section className="card card-danger" aria-labelledby="delete-h">
        <h2 id="delete-h">{t("settings-delete-title")}</h2>
        <div className="row">
          <div className="row-main">
            <span className="dn-help">{t("settings-delete-explain")}</span>
          </div>
          <div className="row-actions">
            <Button
              ref={triggerRef}
              variant="danger"
              icon={<Trash2 {...ICON} aria-hidden="true" />}
              onClick={() => void openConfirm()}
            >
              {t("settings-delete-button")}
            </Button>
          </div>
        </div>
      </section>
      <ConfirmDialog
        open={confirming}
        onOpenChange={(o) => {
          if (!deleting) setConfirming(o);
        }}
        title={t("settings-delete-confirm-title")}
        confirmLabel={t("settings-delete-confirm")}
        busy={deleting}
        ready={summary !== null}
        error={deleteError}
        onConfirm={() => void deleteAll()}
        returnFocusTo={triggerRef}
      >
        <p>{t("settings-delete-intro")}</p>
        <ul aria-busy={summary === null || undefined}>
          <li>{database}</li>
          <li>{projects}</li>
          <li>
            {modelsBefore}
            {/* i18n-ok: the name of a command, written as it is typed */}
            <code>dn</code>
            {modelsAfter}
          </li>
          <li>
            {keys}
            {summary?.keychain.problem != null && (
              <InlineMessage tone="warning">
                {t("settings-delete-keys-problem", { problem: summary.keychain.problem })}
              </InlineMessage>
            )}
          </li>
          <li>{t("settings-delete-app-storage")}</li>
          <li>{t("settings-delete-logs")}</li>
        </ul>
        <p>
          <strong>{t("settings-delete-cant-undo")}</strong>{" "}
          {summary?.encrypted === true ? t("settings-delete-after-restart") : t("settings-delete-after")}
        </p>
      </ConfirmDialog>
    </>
  );
}
