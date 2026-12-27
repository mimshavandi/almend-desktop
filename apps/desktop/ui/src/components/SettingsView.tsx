import { Activity, BadgeCheck, BookMarked, Blocks, Boxes, Cpu, ExternalLink, Info, KeyRound, List, ListChecks, Mic, RefreshCw, MonitorSmartphone, Plus, SlidersHorizontal, Sparkles, Trash2, Wrench } from "lucide-react";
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
  type SlotInfo,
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
  type SelectGroup,
  type TabItem,
} from "./primitives";
import { ConfirmDialog } from "./ConfirmDialog";
import { AddonsPage } from "./Addons";
import { Licences } from "./Licences";
import { ActivityLog } from "./ActivityLog";
import { AnswerLimit } from "./AnswerLimit";
import { ConnectCard } from "./Connect";
import { McpServersCard } from "./McpServers";
import { SandboxPermissionCard } from "./SandboxPermission";
import { RemoteServersCard } from "./RemoteServers";
import { SkillsCard } from "./Skills";
import { NodeSettings } from "./NodeSettings";
import { PlanSettings } from "./PlanSettings";
import { MemoryPage } from "./Memory";
import { VoicePage } from "./VoiceSettings";
import { Updates } from "./Updates";
import { StoredOnThisComputer } from "./StoredOnThisComputer";
import { LocalModelsCard, formatBytes } from "./LocalModels";
import { ContextSize, ContextSizeTarget } from "./ContextSize";
import { NativeSearch, searchNote } from "./NativeSearch";
import { DefaultsContext, SetDefault, type Defaults } from "./SetDefault";
import { DATA_FILES_SENT, NODE_TEXT, NODE_TITLE, PROJECT_INSTRUCTIONS_SENT, WEB_SEARCH_SENT } from "./privacyText";
import { useToast } from "./toast";
import { useTourText } from "../tour/text";
import { useTour } from "../tour/TourProvider";

export type SettingsSection = "general" | "models" | "voice" | "tools" | "activity" | "skills" | "memory" | "node" | "plan" | "addons" | "about";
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

const SECTIONS: { id: SettingsSection; label: string; icon: typeof Cpu }[] = [
  { id: "general", label: "General", icon: SlidersHorizontal },
  { id: "models", label: "Models", icon: Boxes },
  { id: "voice", label: "Voice", icon: Mic },
  { id: "tools", label: "Tools", icon: Wrench },
  { id: "activity", label: "Activity", icon: ListChecks },
  { id: "skills", label: "Skills", icon: Sparkles },
  { id: "memory", label: "Memory", icon: BookMarked },
  { id: "node", label: "Devices", icon: MonitorSmartphone },
  { id: "plan", label: "Plan", icon: BadgeCheck },
  // Only in a build with add-ons (ADR-0013); the regular build never shows it.
  { id: "addons", label: "Add-ons", icon: Blocks },
  { id: "about", label: "About", icon: Info },
];

const MODEL_TABS: TabItem<ModelsTab>[] = [
  { id: "device", label: "On this device" },
  { id: "servers", label: "Model servers" },
  { id: "providers", label: "Providers" },
];

const ROUTE_PREF = "dn.settings";

/** The last Settings page the user had open (a per-window convenience; may be unavailable). */
export function lastSettingsRoute(): SettingsRoute {
  try {
    const v = JSON.parse(localStorage.getItem(ROUTE_PREF) ?? "null") as Partial<SettingsRoute> | null;
    const section = SECTIONS.find((x) => x.id === v?.section)?.id ?? "general";
    const tab = MODEL_TABS.find((t) => t.id === v?.tab)?.id;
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
}: Props) {
  const contextTarget = useMemo(
    () => ({ focus: route.focus ?? null, onSaved: (m: string) => onContextSizeSaved?.(m) }),
    [route.focus, onContextSizeSaved],
  );
  const toast = useToast();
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
        toast({ tone: "error", title: `Couldn't check for add-ons. ${errorMessage(e)}` });
      });
  }, [api, toast]);
  const sections = SECTIONS.filter((x) => x.id !== "addons" || hasAddons);
  const section = sections.some((x) => x.id === route.section) ? route.section : "general";
  const tab: ModelsTab = route.tab ?? "device";
  const title = SECTIONS.find((x) => x.id === section)?.label ?? "Settings";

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

  const save = async (catalog: ModelCatalog, next: Settings, what: string, done?: string) => {
    try {
      const settings = await api.updateSettings(next);
      set({ ...catalog, settings });
      toast({ tone: "success", title: done ?? `${what} saved` });
    } catch (e) {
      toast({ tone: "error", title: `Couldn't save ${what.toLowerCase()}. ${errorMessage(e)}` });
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
        <div className="card" aria-busy="true" aria-label="Loading models">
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
              Retry
            </Button>
          }
        >
          Couldn't load your models. {load.message}
        </InlineMessage>
      )}
    </>
  );

  return (
    <ContextSizeTarget.Provider value={contextTarget}>
    <section className="settings" aria-labelledby="settings-h">
      <div className="settings-layout">
        <nav className="settings-nav" aria-label="Settings sections">
          <ul ref={navRef} onKeyDown={onNavKey}>
            {sections.map(({ id, label, icon: Icon }) => (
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
                  {label}
                </button>
              </li>
            ))}
          </ul>
        </nav>
        <div className={`settings-column${section === "activity" ? " wide" : ""}`}>
          {/* Narrow windows: the section list becomes this select (CSS shows one of the two). */}
          <div className="settings-select">
            <label htmlFor="settings-section" className="dn-visually-hidden">
              Settings section
            </label>
            <select
              id="settings-section"
              className="dn-select dn-native-select"
              value={section}
              onChange={(e) => go(e.target.value as SettingsSection)}
            >
              {sections.map((x) => (
                <option key={x.id} value={x.id}>
                  {x.label}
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
                  onTab={(t) => onRoute({ section: "models", tab: t })}
                  onCatalog={set}
                  onSave={(next, what, done) => void save(load.catalog, next, what, done)}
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

          {section === "skills" && <SkillsCard api={api} />}

          {section === "voice" && <VoicePage api={api} />}
          {section === "activity" && <ActivityLog api={api} />}

          {section === "memory" && <MemoryPage api={api} />}

          {section === "node" && <NodeSettings key={route.remove ?? ""} api={api} remove={route.remove} />}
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
  onSave: (s: Settings, what: string, done?: string) => void;
}) {
  const s = catalog.settings;
  // A download finished: pickers and the composer should see the new model.
  const toast = useToast();
  const refreshCatalog = useCallback(() => {
    void api
      .listModels()
      .then(onCatalog)
      // Say so: the pickers would otherwise miss the model that just finished (#141).
      .catch((e: unknown) =>
        toast({ tone: "error", title: `Couldn't refresh the model list. ${errorMessage(e)}` }),
      );
  }, [api, onCatalog, toast]);
  // An almend:// add-model link opens On this device, where the add panel is.
  const shown: ModelsTab = addLink !== null ? "device" : tab;
  const defaults: Defaults = {
    catalog,
    setDefault: (slot, modelRef, name) =>
      onSave(
        { ...s, slots: { ...s.slots, [slot.slot_id]: modelRef } },
        `${slot.label} model`,
        slot.slot_id === "chat" ? `New chats will use ${name}` : `Now used for ${slot.label}`,
      ),
  };
  return (
    <DefaultsContext.Provider value={defaults}>
      <section className="card" aria-labelledby="slots-h">
        <h2 id="slots-h">Model for each task</h2>
        <p className="dn-help">A task without a model shows a message instead of quietly using another one.</p>
        {catalog.slots.map((slot) => (
          <SlotRow
            key={slot.slot_id}
            slot={slot}
            catalog={catalog}
            {...(slot.slot_id === "embed" && (s.slots["embed"] ?? "") === ""
              ? { note: <p className="dn-help row-note">No model chosen: project files are searched by keywords.</p> }
              : {})}
            {...(slot.slot_id === "fast" ? { note: backgroundNote(catalog, s.slots["fast"] ?? "") } : {})}
            onChange={(model) => {
              const slots = { ...s.slots };
              if (model === "") delete slots[slot.slot_id];
              else slots[slot.slot_id] = model;
              onSave(
                { ...s, slots },
                `${slot.label} model`,
                slot.slot_id === "fast" && model !== "" ? `Now used for ${slot.label}` : undefined,
              );
            }}
          />
        ))}
        <ThinkingDefaultRow
          catalog={catalog}
          onChange={(level) => {
            const next = { ...s };
            if (level === null) delete next.default_thinking;
            else next.default_thinking = level;
            onSave(next, "Thinking level for new chats");
          }}
        />
      </section>

      <Tabs label="Where models come from" idBase="models" items={MODEL_TABS} value={shown} onChange={onTab} />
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
              <p className="dn-help settings-note">Downloaded models are stored in {info.models_dir}</p>
            )}
            {info?.dev_fake_model === true && (
              <section className="card" aria-labelledby="dev-h">
                <h2 id="dev-h">Development</h2>
                <div className="row">
                  <div className="row-main">
                    <span className="row-title">Dev fake model</span>
                    <span className="dn-help">
                      Streams a canned reply so the app works without a real model. Development builds only.
                    </span>
                  </div>
                  <Badge tone="local" icon={<Cpu size={12} strokeWidth={1.5} aria-hidden="true" />}>
                    Ready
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
    </DefaultsContext.Provider>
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
  const [slow, setSlow] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setSlow(false);
    if (status.state !== "checking") return;
    const t = setTimeout(() => setSlow(true), KEYCHAIN_SLOW_MS);
    return () => clearTimeout(t);
  }, [status.state]);
  if (status.state === "ok") return null;
  if (status.state === "checking" && !slow) {
    return <InlineMessage tone="info">Checking your system keychain for saved keys…</InlineMessage>;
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
  const message =
    status.state === "checking"
      ? "Your system keychain is locked or not answering, so Almend can't tell which API keys are saved. If it asked for a password, answer it, then choose Retry."
      : status.message;
  return (
    <InlineMessage
      tone="warning"
      action={
        <Button size="sm" variant="secondary" loading={busy} onClick={() => void retry()}>
          Retry
        </Button>
      }
    >
      {message}
      {error !== null && ` ${error}`}
    </InlineMessage>
  );
}

/** Under the Background row: nothing chosen (jobs wait), or the chosen model is gone. */
function backgroundNote(catalog: ModelCatalog, current: string): ReactNode {
  if (current === "") {
    return <p className="dn-help row-note">No model chosen: background jobs that need one wait and say why.</p>;
  }
  const model = catalog.models.find((m) => m.model_ref === current);
  if (model?.available) return null;
  const name = model?.label ?? current.split(":").pop() ?? current;
  return (
    <InlineMessage tone="warning">
      {name} isn&rsquo;t available any more. Choose another; background jobs wait until then.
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
  const levels = levelsFor(catalog, catalog.settings.slots["chat"] ?? null);
  if (levels.length === 0) return null;
  const current = effectiveLevel(catalog.settings.default_thinking ?? null, null, levels);
  return (
    <div className="row">
      <div className="row-main">
        <label htmlFor="thinking-default" className="row-title">
          Thinking level for new chats
        </label>
        <span id="thinking-default-d" className="dn-help">
          How much the model thinks before it answers. Each chat can change it. A chat on a model without the level uses Auto.
        </span>
      </div>
      <Select
        id="thinking-default"
        value={current ?? ""}
        groups={[{ label: "", options: levels.map((l) => ({ value: l, label: wordFor(l, levels) })) }]}
        placeholder="Auto"
        emptyText=""
        aria-describedby="thinking-default-d"
        onValueChange={(v) => onChange(v === "" ? null : (v as ThinkingLevel))}
      />
    </div>
  );
}

function SlotRow({
  slot,
  catalog,
  note,
  onChange,
}: {
  slot: SlotInfo;
  catalog: ModelCatalog;
  /** Shown under the selector (the Project search model's offer and download). */
  note?: ReactNode;
  onChange: (model: string) => void;
}) {
  const current = catalog.settings.slots[slot.slot_id] ?? "";
  const usable = catalog.models.filter((m) => m.capabilities.includes(slot.capability));
  const groups: SelectGroup[] = [
    {
      label: "On this device",
      options: usable
        .filter((m) => m.source === "local" || m.source === "dev")
        .map((m) => ({ value: m.model_ref, label: m.label })),
    },
    ...catalog.remote_servers.map((r) => ({
      label: r.name,
      options: usable
        .filter((m) => m.model_ref.startsWith(`remote:${r.id}:`))
        .map((m) => ({ value: m.model_ref, label: m.label.replace(`${r.name} · `, "") })),
    })),
    ...catalog.providers.map((p) => ({
      label: p.name,
      options: usable
        .filter((m) => m.model_ref.startsWith(`byok:${p.id}:`))
        .map((m) => ({
          value: m.model_ref,
          label: m.label.replace(`${p.name} · `, ""),
          disabled: !m.available,
          ...(m.available ? {} : { hint: "Not in this build yet" }),
        })),
    })),
  ];
  // A saved choice the list doesn't have (a model that went away, or an id that changed) is said, not shown as empty.
  if (current !== "" && !usable.some((m) => m.model_ref === current)) {
    groups.unshift({
      label: "Saved choice",
      options: [{ value: current, label: "Model not found", disabled: true }],
    });
  }
  const id = `slot-${slot.slot_id}`;
  return (
    <div className="row">
      <div className="row-main">
        <label htmlFor={id} className="row-title">
          {slot.label}
        </label>
        <span id={`${id}-d`} className="dn-help">
          {slot.description}
        </span>
      </div>
      <Select
        id={id}
        value={current}
        groups={groups}
        placeholder="Not set"
        emptyText="No models yet. Download one under On this device, or add a key under Providers."
        aria-describedby={`${id}-d`}
        onValueChange={onChange}
      />
      {note}
    </div>
  );
}

/**
 * A provider's models, once its key is saved (#219, #1138). One row each: the name and its context
 * size on the left, the "Default for…" menu on the right, and under them a line for the model's own
 * web search. The search warning is said once, above the models.
 */
function ProviderModels({
  api,
  catalog,
  provider,
}: {
  api: Api;
  catalog: ModelCatalog;
  provider: ProviderInfo;
}) {
  const models = catalog.models.filter((m) => m.model_ref.startsWith(`byok:${provider.id}:`));
  if (models.length === 0) return null;
  return (
    <>
      {models.some((m) => m.available) && (
        <InlineMessage tone="info">
          <strong>Models that search the web.</strong> {searchNote(provider)}
        </InlineMessage>
      )}
      <ul className="provider-models" aria-label={`${provider.name} models`}>
        {models.map((m) => {
          const name = m.label.replace(`${provider.name} · `, "");
          return (
            <li key={m.model_ref} className="model-row" data-testid="provider-model">
              <div className="model-row-head">
                <div className="model-row-name">
                  <span className="row-title">{name}</span>
                  {!m.available && <span className="dn-help">{m.note ?? "Not in this build yet"}</span>}
                  {m.available && <ContextSize api={api} modelRef={m.model_ref} name={name} provider={provider.name} />}
                </div>
                <span className="row-actions">
                  <SetDefault modelRef={m.model_ref} name={name} menuLabel="Default for…" />
                </span>
              </div>
              {m.available && <NativeSearch api={api} modelRef={m.model_ref} name={name} />}
            </li>
          );
        })}
      </ul>
    </>
  );
}

/** The key badge in a provider's row. */
function KeyBadge({ state }: { state: ProviderInfo["key"] }) {
  if (state === "saved") return <Badge tone="success">Key saved</Badge>;
  if (state === "none") return <Badge tone="neutral">No key</Badge>;
  return (
    <span title="Can't tell whether a key is saved: see the keychain message above this list.">
      <Badge tone="warning">Can't tell</Badge>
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
      toast({ tone: "success", title: `Works: ${p.name} lists ${n} model${n === 1 ? "" : "s"}.` });
    } catch (e) {
      toast({ tone: "error", title: `${p.name}: ${errorMessage(e)}` });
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
      if (failed === null) toast({ tone: "success", title: `${p.name}'s models are up to date.` });
    } catch (e) {
      toast({ tone: "error", title: `${p.name}: ${errorMessage(e)}` });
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
        title: `${p.name} key removed`,
        duration: 10_000,
        action: {
          label: "Undo",
          onAction: () => {
            void api
              .restoreProviderKey(p.id)
              .then((c) => {
                onCatalog(c);
                toast({ tone: "success", title: `${p.name} key restored` });
              })
              .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
          },
        },
      });
    } catch (e) {
      toast({ tone: "error", title: `Couldn't remove the key. ${errorMessage(e)}` });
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
      Add provider
    </Button>
  );

  return (
    <section className="card" aria-labelledby="keys-h" data-testid="providers">
      <div className="card-head">
        <h2 id="keys-h">Providers</h2>
        {catalog.providers.length > 0 && addButton}
      </div>
      <p className="dn-help">
        Bring your own key. Keys are never shown again after you save them. Storage: {catalog.key_store}. Messages in chats
        that use a provider's models are sent to that provider under your account with them. {WEB_SEARCH_SENT}
      </p>
      {presetsFailed !== null && (
        <InlineMessage tone="error">
          Couldn't load the free plans, so what each provider does with your data isn't shown. {presetsFailed}
        </InlineMessage>
      )}
      {catalog.providers.length === 0 ? (
        <EmptyState title="No providers yet" action={addButton}>
          Start from a free plan, or add a key for a provider you use.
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
                    {preset !== null ? "Free plan · " : ""}
                    {models === 1 ? "1 model" : `${models} models`}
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
                          Retry
                        </Button>
                      }
                    >
                      {p.models_error}
                    </InlineMessage>
                  )}
                  {p.models_listing && (
                    <span className="dn-help" role="status">
                      Listing {p.name}'s models…
                    </span>
                  )}
                </div>
                <div className="compact-icons">
                  <IconButton
                    size="sm"
                    label={`${p.key === "saved" ? "Replace" : "Set"} key for ${p.name}`}
                    onClick={(e) => open("key", p.id, e.currentTarget)}
                  >
                    <KeyRound {...ICON} aria-hidden="true" />
                  </IconButton>
                  {p.key === "saved" && (
                    <IconButton
                      size="sm"
                      label={`Test ${p.name}`}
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
                      label={`Refresh ${p.name}'s models`}
                      aria-busy={busy === `refresh:${p.id}`}
                      onClick={() => {
                        if (busy === null) void refresh(p);
                      }}
                    >
                      <RefreshCw {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {models > 0 && (
                    <IconButton size="sm" label={`Models of ${p.name}`} onClick={(e) => open("models", p.id, e.currentTarget)}>
                      <List {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {(preset !== null || p.terms_url !== undefined) && (
                    <IconButton
                      size="sm"
                      label={`Data use and terms of ${p.name}`}
                      onClick={(e) => open("terms", p.id, e.currentTarget)}
                    >
                      <Info {...ICON} aria-hidden="true" />
                    </IconButton>
                  )}
                  {p.key === "saved" && (
                    <IconButton
                      size="sm"
                      label={`Remove key for ${p.name}`}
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
        title="Add provider"
        description="Providers with a free plan. You paste your own key; it's saved in your system keychain. Each says what the provider does with what you send, from its own terms."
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
              ? `${shown.key === "saved" ? "Replace" : "Set"} key for ${shown.name}`
              : dialog.kind === "models"
                ? `Models of ${shown.name}`
                : `${shown.name}: data use and terms`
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
          {dialog.kind === "models" && <ProviderModels api={api} catalog={catalog} provider={shown} />}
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
                <Badge tone="neutral">Depends on your region</Badge>
                <span className="dn-help">
                  Used for training and read by people, unless you're in the EEA, Switzerland or the UK.
                </span>
              </>
            )}
          </span>
          <p className="dn-help">
            {preset.summary} {preset.limits}
          </p>
          <span className="dn-help free-plan-checked">Checked {checkedOn(preset.checked)}</span>
        </>
      )}
      {p.id === "gemini" && <GeminiRegionRow api={api} catalog={catalog} onCatalog={onCatalog} />}
      <div className="mcp-form-actions">
        {(preset?.data_use_source ?? p.terms_url) !== undefined && (
          <Button
            variant="ghost"
            aria-label={`${p.name}'s terms (opens in your browser)`}
            icon={<ExternalLink {...ICON} aria-hidden="true" />}
            onClick={() => void api.openLink((preset?.data_use_source ?? p.terms_url) as string).catch(() => undefined)}
          >
            Their terms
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
      setError("Paste the key first.");
      return;
    }
    if (regionPreset !== null && region === undefined) {
      setError("Say where you are first.");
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
      toast({ tone: "success", title: `${provider.name} key saved` });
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
      aria-label={`${provider.name} API key`}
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
        placeholder={provider.key === "saved" ? "Paste a new key to replace it" : "Paste API key"}
        value={key}
        error={error}
        help={
          provider.key === "saved"
            ? "Key saved."
            : provider.key === "none"
              ? "No key yet."
              : "Can't tell whether a key is saved: see the keychain message on the Providers page."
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
          {confirming ? "Use it anyway" : "Save key"}
        </Button>
        {confirming && (
          <Button variant="ghost" onClick={() => setConfirming(false)}>
            Back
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
  const tour = useTour();
  const tourText = useTourText();
  const [waiting, setWaiting] = useState(0);
  const reportProblem = async () => {
    try {
      await api.reportProblem("problem");
      toast({ tone: "info", title: "Opened the report form in your browser" });
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  // Through the same native "Open link?" confirm as links in answers (`open_link`).
  const openPage = async (url: string) => {
    try {
      await api.openLink(url);
    } catch (e) {
      toast({ tone: "error", title: `Couldn't open the page. ${errorMessage(e)}` });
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
        <h2 id="about-h">Version</h2>
        <div className="row">
          <div className="row-main">
            <span className="row-title about-brand">
              <AlmendLockup height="var(--dn-space-6)" />
              <span>Desktop {info?.version ?? ""}</span>
            </span>
            {(info?.channel != null || info?.commit != null) && (
              <span className="dn-help">
                {[info.channel === "preview" ? "Preview build (unsigned)" : info.channel, info.commit && `commit ${info.commit}`]
                  .filter(Boolean)
                  .join(", ")}
              </span>
            )}
            <span className="dn-help">
              Answers come from the AI model you choose, on this computer or from a provider you add a key for. Almend
              doesn't check them: they can be wrong or made up, so verify anything important.
            </span>
          </div>
        </div>
        {info !== null && (
          <Updates api={api} mode={info.updates} initial={launchUpdate} reveal={revealUpdates} />
        )}
      </section>

      <section className="card" aria-labelledby="privacy-h">
        <h2 id="privacy-h">
          Privacy
          {waiting > 0 && (
            <>
              {" "}
              <Badge tone="warning">
                <span aria-hidden="true">{waiting}</span>
                <span className="dn-visually-hidden">
                  {waiting} activity {waiting === 1 ? "row needs" : "rows need"} your answer
                </span>
              </Badge>
            </>
          )}
        </h2>
        <p className="dn-help">Almend collects no usage data. There is no Almend account and no Almend server.</p>
        <h3 id="data-flow-h" className="card-subhead">
          Where your data goes
        </h3>
        <ul className="data-flow" aria-labelledby="data-flow-h">
          <li>
            <span className="row-title">On this computer</span>
            <span className="dn-help">
              Chats and settings are stored in {info?.data_dir ?? "the app data folder"}. Provider keys and sign-ins are
              kept in your system keychain. Local models answer without sending anything off this computer.
            </span>
          </li>
          <li>
            <span className="row-title">Model providers you add a key for</span>
            <span className="dn-help">
              Messages in chats that use a provider's models are sent to that provider under your account with them, and
              their terms apply. {PROJECT_INSTRUCTIONS_SENT} {DATA_FILES_SENT} {WEB_SEARCH_SENT}
            </span>
          </li>
          <li>
            <span className="row-title">Hugging Face</span>
            <span className="dn-help">Downloading a model fetches it from Hugging Face. Your chats are never sent there.</span>
          </li>
          <li>
            <span className="row-title">{NODE_TITLE}</span>
            <span className="dn-help">{NODE_TEXT}</span>
          </li>
          <li>
            <span className="row-title">Tool servers (MCP)</span>
            <span className="dn-help">
              A tool server you add receives what its tools are asked to do, which can include text from your chat.
              Read-only tools run without asking. Tools that change something ask for your approval first, unless you
              allowed that tool for the chat.
            </span>
          </li>
          {info?.updates === "self_update" && (
            <li>
              <span className="row-title">GitHub, for updates</span>
              <span className="dn-help">
                When you select Check for updates, once when Almend starts if you turned that on, and the download after
                you confirm an update. Nothing else is sent.
              </span>
            </li>
          )}
        </ul>
      </section>

      <section className="card" aria-labelledby="help-h">
        <h2 id="help-h">Help and legal</h2>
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
              Report a problem
            </Button>
            <span className="dn-help">
              A form on GitHub with the app version and your operating system filled in. Nothing from your chats is sent.
              To report an answer, use the flag under it.
            </span>
          </li>
          <li>
            <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={() => void openPage(PRIVACY_URL)}>
              Privacy policy
            </Button>
            <span className="dn-help">What Almend does with your data, on almend.ai.</span>
          </li>
          <li>
            <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={() => void openPage(ACCESSIBILITY_URL)}>
              Accessibility
            </Button>
            <span className="dn-help">How accessible Almend is and how to report a barrier, on almend.ai.</span>
          </li>
        </ul>
        <p className="dn-help">Almend asks before it opens a page in your browser.</p>
        <Licences />
      </section>
    </>
  );
}

function GeneralPage({ api, info }: { api: Api; info: AppInfo | null }) {
  const toast = useToast();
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
      setDeleteError(`Couldn't check what is stored. ${errorMessage(e)}`);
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
      toast({ tone: "success", title: "All local data deleted" });
      // Start over with an empty app (also drops anything the window kept in memory).
      window.setTimeout(() => window.location.reload(), 600);
    } catch (e) {
      setDeleteError(errorMessage(e));
      setDeleting(false);
    }
  };

  const dataDir = summary?.data_dir ?? info?.data_dir ?? null;
  const modelsDir = summary?.models_dir ?? info?.models_dir ?? null;

  return (
    <>
      <AnswerLimit api={api} />
      <StoredOnThisComputer api={api} />

      <section className="card card-danger" aria-labelledby="delete-h">
        <h2 id="delete-h">Delete local data</h2>
        <div className="row">
          <div className="row-main">
            <span className="dn-help">
              Chats, projects, settings, tool history, downloaded models, and the keys and sign-ins Almend saved in your
              keychain, and the key that opens them. You can't undo this.
            </span>
          </div>
          <div className="row-actions">
            <Button
              ref={triggerRef}
              variant="danger"
              icon={<Trash2 {...ICON} aria-hidden="true" />}
              onClick={() => void openConfirm()}
            >
              Delete all local data
            </Button>
          </div>
        </div>
      </section>
      <ConfirmDialog
        open={confirming}
        onOpenChange={(o) => {
          if (!deleting) setConfirming(o);
        }}
        title="Delete all local data?"
        confirmLabel="Delete all data"
        busy={deleting}
        ready={summary !== null}
        error={deleteError}
        onConfirm={() => void deleteAll()}
        returnFocusTo={triggerRef}
      >
        <p>This deletes from this computer:</p>
        <ul aria-busy={summary === null || undefined}>
          <li>
            The database{dataDir !== null ? ` in ${dataDir}` : ""}:{" "}
            {summary === null
              ? "every chat"
              : `${summary.conversations} ${summary.conversations === 1 ? "chat" : "chats"}`}
            {" "}(and recently deleted ones),{" "}
            {summary === null
              ? "their artifacts"
              : `${summary.artifacts} ${summary.artifacts === 1 ? "artifact" : "artifacts"}`}
            , settings and tool history
          </li>
          <li>
            {summary === null
              ? "Projects"
              : `${summary.projects} ${summary.projects === 1 ? "project" : "projects"}`}
            , with their instructions and the copies of their files
          </li>
          <li>
            Downloaded models{modelsDir !== null ? ` in ${modelsDir}` : ""}
            {summary !== null && (summary.models_bytes > 0 ? ` (${formatBytes(summary.models_bytes)})` : " (none)")}, also
            the ones the <code>dn</code> command-line tool uses
          </li>
          <li>
            Keys in your system keychain
            {summary?.encrypted === true && ", including the key that opens your data"}
            {summary !== null &&
              (summary.keychain.entries.length > 0
                ? `: ${summary.keychain.entries.join(", ")}`
                : summary.keychain.problem === null
                  ? ": none saved"
                  : "")}
            {summary?.keychain.problem != null && (
              <InlineMessage tone="warning">
                Couldn't check all of them. {summary.keychain.problem}
              </InlineMessage>
            )}
          </li>
          <li>App storage of this window</li>
        </ul>
        <p>
          <strong>This can't be undone.</strong>{" "}
          {summary?.encrypted === true && "Almend restarts to finish deleting. "}Your accounts with providers are not affected. Skills you wrote
          yourself stay in your skills folder.
        </p>
      </ConfirmDialog>
    </>
  );
}
