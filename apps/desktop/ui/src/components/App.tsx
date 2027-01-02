import { PanelLeft, PanelRight } from "lucide-react";
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { api as realApi, type Api } from "../ipc/commands";
import {
  errorMessage,
  isIpcError,
  messageText,
  type AddonViewSummary,
  type AppInfo,
  type ApprovalDecision,
  type BlockAction,
  type SentBlock,
  type ApprovalPrompt,
  type ArtifactDetail,
  type ArtifactSummary,
  type ChatEvent,
  type ChatVersions,
  type MessageVersions,
  type Conversation,
  type SkillInfo,
  type TurnStarted,
  type Id,
  type McpServerStatus,
  type ModelCatalog,
  type PinKind,
  type Pins,
  type Project,
  type ProjectSummary,
  type ReportKind,
  type AddModelLink,
  type AddonConsentRequest,
  type Settings,
  type StartNotice,
  type ThinkingLevel,
  type UnknownOutcome,
  type UpdateCheck,
} from "../ipc/types";
import { markArtifact } from "../artifactMarks";
import { addTab, closeTab, tabsAfterLoad } from "../artifactTabs";
import { autoRepairs, liveVersions } from "../autoRepair";
import { LEVEL_WORDS, alwaysThinks, wordFor, effectiveLevel, levelsFor, startingLevel } from "../thinking";
import { onHubDownloadFinished } from "../hubDownloads";
import { chatModel, chatModelReady, describeModel, modelName, providerName } from "../models";
import { artifactFrameUrl, isMac, mod } from "../platform";
import { chatReducer, initialChat } from "../state/chat";
import { AddonConsent } from "./AddonConsent";
import { ArtifactPane, NO_ARTIFACT_TOOLS, frameKeyEvents } from "./ArtifactPane";
import { configureBlocks } from "./InlineBlock";
import { configureFiles } from "./FileCard";
import { configureSources } from "./Sources";
import { CloudConsentDialog } from "./CloudConsentDialog";
import { AddonView } from "./AddonView";
import { resetAt, type RateLimit } from "./RateLimited";
import { ChatView, type ArtifactCardInfo, type Found } from "./ChatView";
import { PictureLoader } from "./MessagePictures";
import { ChatModelPicker, pickerGroups } from "./ChatModelPicker";
import { ThinkingPicker } from "./ThinkingPicker";
import { SearchDialog } from "./SearchDialog";
import { ChatTitle } from "./ChatTitle";
import { usePresets } from "./FreePlans";
import { ProjectHome, type SettingsTarget } from "./ProjectHome";
import { ArtifactsPage } from "./ArtifactsPage";
import { ProjectsPage } from "./ProjectsPage";
import { NewProjectView, ProjectSettings, type ProjectDraft } from "./ProjectView";
import { ConfirmDialog } from "./ConfirmDialog";
import { Badge, Button, ICON, IconButton, InlineMessage, TooltipProvider } from "./primitives";
import { SettingsView, lastSettingsRoute, useKeychainAnswer, type SettingsRoute } from "./SettingsView";
import { usePlanReminder } from "./PlanSettings";
import { useHasPaidFeatures } from "../buildFeatures";
import { Sidebar, type ListState } from "./Sidebar";
import { ToastProvider, useToast } from "./toast";
import { useChatFiles } from "./useChatFiles";
import { useTitlebarDoubleClick } from "../titlebar";
import { StopEverythingButton, useStopEverything } from "./StopEverything";
import { downloadFacts, hasAnswer, hasChatModel } from "../tour/facts";
import type { Facts, ItemId } from "../tour/model";
import { TourProvider } from "../tour/TourProvider";
import { RecoveryKeyDialog } from "./RecoveryKeyDialog";
import { StartActions } from "./StartGate";
import { noteAnswerSpeed } from "../state/speed";
import { useT } from "../messages/useT";

type View =
  | { kind: "chat" }
  | { kind: "settings"; route: SettingsRoute }
  | { kind: "projects" }
  | { kind: "artifacts" }
  | {
      kind: "project";
      id: Id | "new";
      settings?: { focus?: SettingsTarget };
      /**
       * "New project…" from a chat menu: the chat that moves into the project once it is
       * created (`null`: the new chat, before its first message). Part of the view, so leaving
       * the form drops it and a project created later from elsewhere moves nothing.
       */
      into?: Id | null;
    }
  | { kind: "addon"; addon: string; view: string };

/** Errors that mean the chat's model can't answer now; they offer "Choose another model". */
const MODEL_GONE = ["model_unavailable", "model_turned_off", "model_source_required"];

/** Reasoning held back for a frame is shown after this long at the latest. */
const REASONING_WAIT_MS = 100;

export function App({
  api = realApi,
  startNotice = null,
  offerRecovery = false,
}: {
  api?: Api;
  startNotice?: StartNotice | null;
  offerRecovery?: boolean;
}) {
  configureSources(api.messageSources, api.knowledgeStatus);
  configureBlocks(api.blockCheck);
  configureFiles(api.downloadFile);
  return (
    <TooltipProvider>
      <ToastProvider>
        <Shell api={api} startNotice={startNotice} offerRecovery={offerRecovery} />
      </ToastProvider>
    </TooltipProvider>
  );
}

function readPref(key: string, fallback: boolean): boolean {
  try {
    const v = localStorage.getItem(key);
    return v === null ? fallback : v === "1";
  } catch {
    return fallback;
  }
}

// Below this width the artifact pane covers the whole window instead of sitting beside the
// chat (the `max-width: 1023px` rule in styles.css). There it opens only when asked or when an
// artifact arrives, never at launch, so Almend doesn't start behind an empty pane.
const ARTIFACT_OVERLAY_QUERY = "(max-width: 1023px)";

function artifactPaneAtLaunch(): boolean {
  const overlays = typeof window.matchMedia === "function" && window.matchMedia(ARTIFACT_OVERLAY_QUERY).matches;
  return !overlays && readPref("dn.artifacts", true);
}

function writePref(key: string, v: boolean) {
  try {
    localStorage.setItem(key, v ? "1" : "0");
  } catch {
    // Preferences are a convenience; ignore storage failures.
  }
}

function Shell({
  api,
  startNotice,
  offerRecovery,
}: {
  api: Api;
  startNotice: StartNotice | null;
  offerRecovery: boolean;
}) {
  const toast = useToast();
  const t = useT("shell");
  // What the start says about the data (encrypted now, or why it isn't), said once.
  const [noticeOpen, setNoticeOpen] = useState(startNotice?.kind === "not_encrypted");
  // The recovery key's dialog opens by itself once, after the first encrypted start.
  const [recoveryOpen, setRecoveryOpen] = useState(offerRecovery);
  useEffect(() => {
    if (startNotice?.kind === "encrypted") toast({ tone: "success", title: t("shell-start-encrypted") });
    if (startNotice?.kind === "brought_over") {
      const parts = [
        startNotice.data_files > 0 ? t("shell-brought-chats") : null,
        startNotice.model_files > 0 ? t("shell-brought-models") : null,
        startNotice.keys > 0 ? t("shell-brought-keys", { count: startNotice.keys, shown: t.num(startNotice.keys) }) : null,
      ].filter(Boolean);
      toast({
        tone: "success",
        title: t("shell-brought-over", { what: parts.join(", ") }),
        duration: 15000,
      });
      if (startNotice.skipped.length > 0) {
        toast({
          tone: "warning",
          title: t("shell-brought-skipped", { keys: startNotice.skipped.join(", ") }),
          duration: 20000,
        });
      }
    }
    // Once, when the app opens: the notice is the start's, not this render's.
  }, []);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [conversations, setConversations] = useState<Conversation[]>([]);
  // Chat skills (T-SKL-01): the library and the open chat's choice. A new chat keeps its
  // choice here until its first message creates the conversation.
  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [skill, setSkill] = useState<string | null>(null);
  // The thinking level chosen for the open chat (#1548); null = none chosen (Auto, or the default
  // for a chat that isn't made yet).
  const [thinking, setThinking] = useState<ThinkingLevel | null>(null);
  // A chat that isn't made yet, where the person picked Auto on purpose: the default for new chats
  // doesn't apply to it.
  const [autoPicked, setAutoPicked] = useState(false);
  // Counts the person's picks in the open chat: a slower read of the saved level doesn't undo one.
  const thinkingPicks = useRef(0);
  // Which answers of the open chat were written with a skill (message id → label).
  const [answerSkills, setAnswerSkills] = useState<Record<Id, string>>({});
  const [listState, setListState] = useState<ListState>({ kind: "loading" });
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [projectsState, setProjectsState] = useState<ListState>({ kind: "loading" });
  // Pinned projects (the sidebar) and chats (the top of a project's chat list), #1141.
  const [pins, setPins] = useState<Pins>({ projects: [], chats: [] });
  const [searchOpen, setSearchOpen] = useState(false);
  const searchOpenRef = useRef(false);
  searchOpenRef.current = searchOpen;
  // What had focus when Search opened: it gets it back if nothing is chosen.
  const searchReturn = useRef<HTMLElement | null>(null);
  // The project a chat that isn't created yet (no message sent) will belong to.
  const [newChatProject, setNewChatProject] = useState<Id | null>(null);
  // The note before the first incognito chat is open; the open incognito chat is deleted when
  // another chat is opened (a ref: `open` reads it, nothing draws from it).
  const [incognitoNote, setIncognitoNote] = useState(false);
  const incognitoOpenRef = useRef<Id | null>(null);
  /** Incognito chats that were left and not yet deleted (a failure keeps one here to try again). */
  const incognitoLeftRef = useRef<Set<Id>>(new Set());
  const incognitoBusyRef = useRef<Set<Id>>(new Set());
  /** What was last said about a chat's failed deletion: a retry that fails the same way stays quiet. */
  const incognitoToldRef = useRef<Map<Id, string>>(new Map());
  /** Where focus goes when the one-time note closes after Start (the new chat's field). */
  const afterNoteRef = useRef<HTMLElement | null>(null);
  // Unsaved project edits survive a look at a chat and back.
  const [projectDrafts, setProjectDrafts] = useState<Record<Id, ProjectDraft>>({});
  const [view, setView] = useState<View>({ kind: "chat" });
  // Add-on views (ADR-0013 §9.3): the list, and a counter per view that grows when the
  // add-on asks for it to be drawn again.
  const [addonViews, setAddonViews] = useState<AddonViewSummary[]>([]);
  const [viewTicks, setViewTicks] = useState<Record<string, number>>({});
  const [chat, dispatch] = useReducer(chatReducer, initialChat);
  // Message versions in the open chat (on or off, devices to update, forks), read again when
  // the chat changes and when an answer starts or ends.
  const [chatVersions, setChatVersions] = useState<ChatVersions | null>(null);
  const versionsFor = useRef<Id | null>(null);
  const refreshVersions = useCallback(() => {
    const id = chat.conversationId;
    versionsFor.current = id;
    if (id === null) {
      setChatVersions(null);
      return;
    }
    api.chatVersions(id).then(
      (v) => {
        if (versionsFor.current === id) setChatVersions(v);
      },
      (e: unknown) => {
        if (versionsFor.current === id) setError(errorMessage(e));
      },
    );
  }, [api, chat.conversationId]);
  // Read again after an answer, and on the way back from Settings, where a device may have
  // been removed or updated.
  useEffect(() => refreshVersions(), [refreshVersions, chat.streamingId, view.kind]);
  // Sync may have turned versions on or off while the window was in the background.
  useEffect(() => {
    window.addEventListener("focus", refreshVersions);
    return () => window.removeEventListener("focus", refreshVersions);
  }, [refreshVersions]);
  const [loadingMessages, setLoadingMessages] = useState(false);
  const [sentBlocks, setSentBlocks] = useState<SentBlock[]>([]);
  const [error, setError] = useState<string | null>(null);
  // A cloud model was refused for a service's content: the chat offers to allow it (#478).
  const [consent, setConsent] = useState<{ server_id: string; name: string } | null>(null);
  const [consentOpen, setConsentOpen] = useState(false);
  // The chat's own model (#878): chosen before a new chat's first message, kept until it's
  // created; a switch waiting for a service's consent; whether the picker is open.
  const [pendingModel, setPendingModel] = useState<string | null>(null);
  // A switch waiting for the consent dialog, with the chat it is for.
  const [pendingSwitch, setPendingSwitch] = useState<{ ref: string; id: Id | null } | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const pickModelRef = useRef<(ref: string, id: Id | null) => Promise<void>>(async () => undefined);
  // "Retry with another model" waiting for the consent dialog: the model, and the chat it is for.
  const [pendingRetry, setPendingRetry] = useState<{ model: string; id: Id } | null>(null);
  // The chat's own model can't answer (gone, or no key): the error offers the picker (#878).
  const [modelGone, setModelGone] = useState(false);
  // The error is a saved thinking level this version can't read: the message offers a reset to Auto.
  const [thinkingStuck, setThinkingStuck] = useState(false);
  const failed = (e: unknown) => {
    // Refusals the window words itself (#2079); every other error shows the engine's message until #2075.
    const code = isIpcError(e) ? e.code : undefined;
    setError(
      code === "no_vision"
        ? t("shell-error-no-vision")
        : code === "no_vision_chat"
          ? t("shell-error-no-vision-chat")
          : errorMessage(e),
    );
    setModelGone(isIpcError(e) && MODEL_GONE.includes(e.code));
    setThinkingStuck(isIpcError(e) && e.code === "thinking_unreadable");
    const c = isIpcError(e) ? e.consent : undefined;
    setConsent(c?.server_id != null ? { server_id: c.server_id, name: c.name } : null);
  };
  /**
   * A turn that couldn't start. "Busy" means an answer is running in this chat that the screen
   * isn't showing (another window started it, or this one lost track): it is loaded and shown,
   * with its progress and Stop, instead of an error with nothing behind it.
   */
  const showRunningOrFail = async (id: Id, e: unknown, created = false) => {
    if (isIpcError(e) && e.code === "busy") {
      try {
        const messages = await api.listMessages(id);
        // Only into the chat that is open. A chat this very call created may not be in the
        // ref yet (it updates on the next render); an empty new chat is never reopened.
        const stillHere = openIdRef.current === id || (created && openIdRef.current === null);
        if (stillHere && messages.some((m) => m.status === "streaming")) {
          dispatch({ kind: "open", conversationId: id, messages, summary: chat.summary, at: Date.now() });
          return;
        }
      } catch {
        // Falls through to the error below.
      }
    }
    failed(e);
  };
  // Answers that failed because nobody knows the model's context size (design ContextSize):
  // message id → model ref; and the models whose size was saved since.
  const [contextNeeded, setContextNeeded] = useState<Record<Id, string>>({});
  const [rateLimited, setRateLimited] = useState<Record<Id, { limit: RateLimit; at: number }>>({});
  /** Failed answers whose chat is too long for the model: they offer a new chat. */
  const [newChatFor, setNewChatFor] = useState<Id[]>([]);
  const [contextSaved, setContextSaved] = useState<string[]>([]);
  const contextSizeSaved = useCallback(
    (ref: string) => setContextSaved((s) => (s.includes(ref) ? s : [...s, ref])),
    [],
  );
  const [announce, setAnnounce] = useState("");
  const [sidebarOpen, setSidebarOpen] = useState(() => readPref("dn.sidebar", true));
  const [artifactsOpen, setArtifactsOpen] = useState(artifactPaneAtLaunch);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  // Set while Stop everything runs (#1252).
  const stoppingAll = useRef(false);
  const [approvals, setApprovals] = useState<ApprovalPrompt[]>([]);
  const [unknowns, setUnknowns] = useState<UnknownOutcome[]>([]);
  const [servers, setServers] = useState<McpServerStatus[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactSummary[]>([]);
  const [artifactDetails, setArtifactDetails] = useState<Record<Id, ArtifactDetail>>({});
  // Artifacts of the open chat that could not be read, with why: the answer says so, not nothing.
  const [artifactProblems, setArtifactProblems] = useState<Record<Id, string>>({});
  const artifactRefreshes = useRef(0);
  const [openArtifact, setOpenArtifact] = useState<Id | null>(null);
  // Search opened a chat at a message (#1718): the chat shows it highlighted until dismissed.
  const [foundMessage, setFoundMessage] = useState<Found | null>(null);
  // Leaving the chat view ends it: coming back shows the chat as it is.
  useEffect(() => {
    if (view.kind !== "chat") setFoundMessage(null);
  }, [view.kind]);
  // The artifact tabs that are open, per chat, in the order they were opened (this session only).
  const [tabsByChat, setTabsByChat] = useState<Record<Id, Id[]>>({});
  const tabsByChatRef = useRef(tabsByChat);
  tabsByChatRef.current = tabsByChat;
  const openIdRef = useRef<Id | null>(null);
  // A retry is starting (set synchronously, unlike chat.awaiting, which a double click outruns).
  const retrying = useRef(false);
  const announceRef = useRef<((msg: string) => void) | null>(null);
  const shownApprovals = useRef<Set<Id>>(new Set());
  openIdRef.current = chat.conversationId;
  shownApprovals.current = new Set(approvals.map((a) => a.request_id));

  const devFake = info?.dev_fake_model ?? false;
  const ready = chatModelReady(catalog, devFake);
  const activeConversation = conversations.find((c) => c.id === chat.conversationId);
  // The open chat answers with its own model (or the pick for a chat not made yet) whatever the Chat slot holds.
  // Right after the first message the chat is open before the list has it: the pick still stands for it.
  const chatReady = chatModelReady(
    catalog,
    devFake,
    activeConversation === undefined ? pendingModel : activeConversation.model,
  );
  const chatProjectId = chat.conversationId === null ? newChatProject : (activeConversation?.project_id ?? null);
  const chatProject = chatProjectId === null ? undefined : projects.find((p) => p.id === chatProjectId);
  // First-run AI notice (T-STORE-09): shown until dismissed; the dismissal is a setting, so
  // "Delete all local data" brings it back.
  const showAiNotice = catalog !== null && catalog.settings.ai_notice_seen !== true;
  // First-run tour (design: FirstRunGuide): what the app has seen, for its checklist.
  const [artifactOpened, setArtifactOpened] = useState(false);
  const [approvalSeen, setApprovalSeen] = useState(false);
  const approvalWas = useRef(false);
  useEffect(() => {
    if (approvals.length > 0) approvalWas.current = true;
    else if (approvalWas.current) setApprovalSeen(true);
  }, [approvals.length]);
  const paidFeatures = useHasPaidFeatures(api);
  const tourFacts: Facts = {
    ...downloadFacts(catalog),
    hasModel: hasChatModel(catalog),
    chatModelSet: ready,
    hasAnswer: hasAnswer(chat.messages),
    hasArtifact: artifacts.length > 0,
    artifactOpened,
    approvalSeen,
    hasDictation: true,
    hasNode: paidFeatures,
  };
  const showForTour = (id: ItemId) => {
    switch (id) {
      case "get-model":
      case "choose-model":
        return setView({ kind: "settings", route: { section: "models", tab: "device" } });
      case "tools":
      case "memory":
      case "skills":
      case "node":
        return setView({ kind: "settings", route: { section: id } });
      default:
        setSidebarOpen(true);
        return setView({ kind: "chat" });
    }
  };
  const report = useCallback(
    async (kind: ReportKind, messageId: Id | null) => {
      try {
        await api.reportProblem(kind, messageId);
        toast({ tone: "info", title: t("shell-report-opened") });
      } catch (e) {
        toast({ tone: "error", title: errorMessage(e) });
      }
    },
    [api, t, toast],
  );

  // Double-click on the overlay title bar (macOS): what System Settings says, not only zoom (#1046).
  const titlebarDoubleClick = useTitlebarDoubleClick(isMac, () => {
    api.titlebarDoubleClick().catch((e) => toast({ tone: "error", title: errorMessage(e) }));
  });

  // The opt-in launch check (#95): a newer version shows a notice; nothing downloads.
  const [launchUpdate, setLaunchUpdate] = useState<UpdateCheck | null>(null);
  const [updateNotice, setUpdateNotice] = useState(false);
  const [revealUpdates, setRevealUpdates] = useState(false);
  useEffect(() => {
    if (info?.updates !== "self_update") return;
    let alive = true;
    void api
      .launchUpdateCheck()
      .then((r) => {
        if (!alive || r?.status !== "available") return;
        setLaunchUpdate(r);
        setUpdateNotice(true);
      })
      // Silent: the next launch tries again.
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [api, info?.updates]);

  // Add-ons (ADR-0013): their background jobs start in this computer's time zone, and an add-on
  // never answered (or a new version asking for more) opens its consent dialog. The
  // regular build has none, so neither does anything there.
  const [consents, setConsents] = useState<AddonConsentRequest[]>([]);
  useEffect(() => {
    let alive = true;
    void api.addonsStartJobs().catch((e: unknown) => {
      if (alive) toast({ tone: "error", title: t("shell-jobs-start-failed", { reason: errorMessage(e) }) });
    });
    void api
      .addonsPendingConsent()
      .then((c) => {
        if (alive) setConsents(c);
      })
      .catch((e: unknown) => {
        if (alive) toast({ tone: "error", title: t("shell-addons-check-failed", { reason: errorMessage(e) }) });
      });
    return () => {
      alive = false;
    };
  }, [api, toast]);

  // The composer's draft survives a switch to Settings (a link, ⌘,) and back.
  const [draft, setDraft] = useState("");

  // almend://models/add links from the OS open the add-model confirmation (T-INF-12).
  const [addLink, setAddLink] = useState<AddModelLink | null>(null);
  const addLinkRef = useRef<AddModelLink | null>(null);
  addLinkRef.current = addLink;
  useEffect(() => {
    let alive = true;
    const show = (l: AddModelLink) => {
      if (!alive) return;
      addLinkRef.current = l;
      setAddLink(l);
      setView({ kind: "settings", route: { section: "models", tab: "device" } });
    };
    void api
      .watchAddLinks(show)
      .then((pending) => {
        if (pending !== null) show(pending);
      })
      .catch((e: unknown) => {
        if (alive) toast({ tone: "error", title: t("shell-link-unavailable", { reason: errorMessage(e) }) });
      });
    return () => {
      alive = false;
    };
  }, [api, toast]);
  const closeAddLink = useCallback(() => {
    setAddLink(null);
    void api
      .addLinkDone()
      .catch((e: unknown) =>
        toast({ tone: "error", title: t("shell-link-close-failed", { reason: errorMessage(e) }) }),
      );
  }, [api, t, toast]);

  const openLink = useCallback(
    (href: string) => {
      api.openLink(href).catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
    },
    [api, toast],
  );

  const dismissAiNotice = useCallback(async () => {
    const hide = (settings: Settings) =>
      setCatalog((c) => (c === null ? c : { ...c, settings: { ...settings, ai_notice_seen: true } }));
    try {
      // Start from the stored settings, not this render's copy (another screen may have saved).
      const current = await api.getSettings();
      hide(await api.updateSettings({ ...current, ai_notice_seen: true }));
    } catch (e) {
      // The notice stays: hiding it would pretend the choice was saved (#141).
      toast({ tone: "error", title: t("shell-notice-save-failed", { reason: errorMessage(e) }) });
    }
  }, [api, t, toast]);

  const refreshConversations = useCallback(async () => {
    try {
      setConversations(await api.listConversations());
      setListState({ kind: "ready" });
    } catch (e) {
      setListState({ kind: "error", message: errorMessage(e) });
    }
  }, [api]);

  /**
   * Deletes an incognito chat for good (no Undo). A chat that is already gone counts as deleted. A
   * failure is said once and the chat stays in the "left" set: it is tried again when another chat
   * is opened (quietly, unless it works), and the next start deletes it at the latest.
   */
  const discardIncognito = useCallback(
    async (id: Id) => {
      if (incognitoBusyRef.current.has(id)) return;
      incognitoBusyRef.current.add(id);
      try {
        await api.discardIncognitoChat(id);
        incognitoLeftRef.current.delete(id);
        incognitoToldRef.current.delete(id);
      } catch (e) {
        if (isIpcError(e) && e.code === "not_found") {
          incognitoLeftRef.current.delete(id);
          incognitoToldRef.current.delete(id);
        } else {
          const said = errorMessage(e);
          if (incognitoToldRef.current.get(id) !== said) {
            incognitoToldRef.current.set(id, said);
            toast({ tone: "error", title: t("shell-incognito-delete-failed", { reason: said }) });
          }
        }
      } finally {
        incognitoBusyRef.current.delete(id);
      }
      void refreshConversations();
    },
    [api, refreshConversations, t, toast],
  );

  const refreshProjects = useCallback(async () => {
    try {
      // One load, so a failure shows the list's error with Retry, never an empty "nothing pinned".
      const [list, p] = await Promise.all([api.listProjects(), api.listPins()]);
      setProjects(list);
      setPins(p);
      setProjectsState({ kind: "ready" });
    } catch (e) {
      setProjectsState({ kind: "error", message: errorMessage(e) });
    }
  }, [api]);

  // A failed load is shown above the chat with Retry, not hidden behind a stale catalog
  // that would make the composer say no model is set up (#141).
  const [catalogError, setCatalogError] = useState<string | null>(null);
  // A Hugging Face download from Settings finished, wherever the user is now: pickers and
  // the message box must see the new model.
  useEffect(
    () =>
      onHubDownloadFinished((d) => {
        toast({ tone: "success", title: t("shell-download-finished", { label: d.label }) });
        void refreshCatalogRef.current();
      }),
    [toast],
  );
  const refreshCatalogRef = useRef<() => Promise<void>>(async () => {});

  const refreshCatalog = useCallback(async () => {
    try {
      setCatalog(await api.listModels());
      setCatalogError(null);
    } catch (e) {
      setCatalogError(errorMessage(e));
    }
  }, [api]);
  refreshCatalogRef.current = refreshCatalog;
  // The list came back before the keychain answered (#200): take its answer when it comes.
  useKeychainAnswer(api, catalog, setCatalog, setCatalogError);

  const refreshUnknowns = useCallback(
    async (id: Id | null) => {
      if (id === null) {
        setUnknowns([]);
        return;
      }
      try {
        const list = await api.listUnknownOutcomes(id);
        setUnknowns(list);
        if (list.length > 0) announceRef.current?.(t("shell-announce-unknown"));
      } catch {
        setUnknowns([]);
      }
    },
    [api, t],
  );

  // Artifacts of the open chat, with every version (cards need to know which message made
  // which version). `focus` opens that artifact and the pane (it was just created or changed).
  const refreshArtifacts = useCallback(
    async (id: Id | null, focus?: Id) => {
      const run = ++artifactRefreshes.current;
      if (id === null) {
        setArtifacts([]);
        setArtifactDetails({});
        setArtifactProblems({});
        setOpenArtifact(null);
        return;
      }
      try {
        // Summaries are cheap; full versions are fetched for every artifact only when a chat
        // opens (the cards need them), and afterwards only for the one that changed.
        const list = await api.listArtifacts(id);
        const ids = focus !== undefined ? [focus] : list.map((a) => a.id);
        // One artifact that cannot be read must not take the others' cards with it.
        const settled = await Promise.allSettled(ids.map((aid) => api.getArtifact(id, aid)));
        const details = settled.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
        const problems: Record<Id, string> = {};
        settled.forEach((r, i) => {
          if (r.status === "rejected") {
            const title = list.find((a) => a.id === ids[i])?.title ?? t("shell-artifact-fallback");
            problems[ids[i] as Id] = t("shell-artifact-load-failed", { title, reason: errorMessage(r.reason) });
          }
        });
        if (openIdRef.current !== id) return;
        // A read that a later one has overtaken only adds what it found: its list and its
        // tabs are older than what is on screen, and an artifact only gains versions.
        const latest = run === artifactRefreshes.current;
        const opened = focus !== undefined && details.some((d) => d.id === focus);
        if (latest) {
          const tabs = tabsAfterLoad(
            tabsByChatRef.current[id],
            list.map((a) => a.id),
            opened ? focus : undefined,
          );
          setTabsByChat((m) => ({ ...m, [id]: tabs }));
          setArtifacts(list);
          setOpenArtifact((cur) => (opened ? focus : cur !== null && tabs.includes(cur) ? cur : (tabs.at(-1) ?? null)));
        }
        setArtifactProblems((all) => {
          const next = latest && focus === undefined ? {} : { ...all };
          for (const d of details) delete next[d.id];
          return { ...next, ...problems };
        });
        setArtifactDetails((all) => {
          const fresh = Object.fromEntries(details.map((d) => [d.id, d]));
          const merged: Record<Id, ArtifactDetail> = {};
          for (const [aid, d] of Object.entries({ ...all, ...fresh })) {
            const other = all[aid as Id];
            const mine = fresh[aid as Id];
            merged[aid as Id] = other !== undefined && mine !== undefined && other.versions.length > mine.versions.length ? other : d;
          }
          // The latest full read decides which artifacts the chat has.
          if (latest && focus === undefined) {
            return Object.fromEntries(Object.entries(merged).filter(([aid]) => list.some((a) => a.id === aid)));
          }
          return merged;
        });
        if (opened) {
          setArtifactsOpen(true);
          writePref("dn.artifacts", true);
        }
      } catch (e) {
        toast({ tone: "error", title: errorMessage(e) });
      }
    },
    [api, t, toast],
  );

  const artifactCards = useMemo(() => {
    const cards: Record<Id, ArtifactCardInfo[]> = {};
    for (const a of Object.values(artifactDetails)) {
      // The newest version each message made of this artifact.
      const byMessage = new Map<Id, number>();
      for (const v of a.versions) {
        if (v.message_id !== null) byMessage.set(v.message_id, Math.max(v.n, byMessage.get(v.message_id) ?? 0));
      }
      for (const [mid, n] of byMessage) {
        (cards[mid] ??= []).push({ id: a.id, title: a.title, type: a.artifact_type, version: n });
      }
    }
    return cards;
  }, [artifactDetails]);

  // Every artifact of the chat by its latest version, from the list, for a card whose version
  // names no message of this chat.
  const chatArtifactCards = useMemo<ArtifactCardInfo[]>(
    () => artifacts.map((a) => ({ id: a.id, title: a.title, type: a.artifact_type, version: a.latest_n })),
    [artifacts],
  );

  const open = useCallback(
    // `keepView`: load the chat without switching to it (startup, where the user may already
    // have opened Settings or a project while the list was loading).
    async (id: Id | null, { keepView = false }: { keepView?: boolean } = {}) => {
      if (!keepView) setView({ kind: "chat" });
      // Leaving an incognito chat deletes it for good, once the other chat is showing (a chat that
      // fails to load stays, and so does the one on screen); opening it again does not.
      const leaving = incognitoOpenRef.current !== id ? incognitoOpenRef.current : null;
      if (leaving !== null) {
        incognitoOpenRef.current = null;
        incognitoLeftRef.current.add(leaving);
      }
      if (id !== null) incognitoLeftRef.current.delete(id);
      const discardLeft = () => {
        for (const left of [...incognitoLeftRef.current]) if (left !== id) void discardIncognito(left);
      };
      setNewChatProject(null);
      setPendingModel(null);
      setError(null);
      // Opening a chat any way but from a found message shows it as it is.
      setFoundMessage(null);
      void refreshUnknowns(id);
      openIdRef.current = id;
      setOpenArtifact(null);
      void refreshArtifacts(id);
      setSkill(null);
      setThinking(null);
      setAutoPicked(false);
      setThinkingStuck(false);
      thinkingPicks.current = 0;
      setAnswerSkills({});
      if (id !== null) {
        void api
          .getChatThinking(id)
          .then((l) => {
            if (openIdRef.current === id && thinkingPicks.current === 0) setThinking(l);
          })
          .catch((e: unknown) => {
            if (openIdRef.current !== id) return;
            setError(t("shell-thinking-read-failed", { reason: errorMessage(e) }));
            setThinkingStuck(isIpcError(e) && e.code === "thinking_unreadable");
          });
        void api
          .getChatSkill(id)
          .then((s) => {
            if (openIdRef.current === id) setSkill(s);
          })
          .catch((e: unknown) => {
            if (openIdRef.current === id) setError(t("shell-skill-read-failed", { reason: errorMessage(e) }));
          });
        void api
          .listAnswerSkills(id)
          .then((list) => {
            if (openIdRef.current === id) {
              setAnswerSkills(Object.fromEntries(list.map((a) => [a.message_id, a.label])));
            }
          })
          .catch((e: unknown) => {
            if (openIdRef.current === id) setError(t("shell-answer-skills-read-failed", { reason: errorMessage(e) }));
          });
      }
      if (id === null) {
        setSentBlocks([]);
        dispatch({ kind: "open", conversationId: null, messages: [] });
        discardLeft();
      } else {
        setLoadingMessages(true);
        try {
          const [messages, summary, sends] = await Promise.all([
            api.listMessages(id),
            api.getChatSummary(id),
            api.listBlockSends(id),
          ]);
          setSentBlocks(sends);
          dispatch({ kind: "open", conversationId: id, messages, summary, at: Date.now() });
          discardLeft();
        } catch (e) {
          setError(errorMessage(e));
          // The chat that was open is still on screen: it is not deleted.
          if (leaving !== null) {
            incognitoLeftRef.current.delete(leaving);
            incognitoOpenRef.current ??= leaving;
          }
        } finally {
          setLoadingMessages(false);
        }
      }
      composerRef.current?.focus();
    },
    [api, refreshUnknowns, refreshArtifacts, discardIncognito, t],
  );

  // Tool events arrive on their own channel: approval cards show in their conversation,
  // server status shows on the Models page (failures also as a toast).
  useEffect(() => {
    let alive = true;
    void api
      .watchTools((ev) => {
        if (!alive) return;
        if (ev.type === "requested") {
          setApprovals((a) => [...a.filter((x) => x.request_id !== ev.prompt.request_id), ev.prompt]);
          announceRef.current?.(t("shell-announce-approval", { title: ev.prompt.title }));
        } else if (ev.type === "resolved") {
          if (ev.expired && shownApprovals.current.has(ev.request_id)) {
            toast({ tone: "warning", title: t("shell-approval-expired") });
          }
          setApprovals((a) => a.filter((x) => x.request_id !== ev.request_id));
        } else if (ev.type === "mcp_server_removed") {
          setServers((list) => list.filter((x) => x.server_id !== ev.server_id));
        } else {
          setServers((list) => [...list.filter((x) => x.server_id !== ev.status.server_id), ev.status]);
          if (ev.status.state === "failed") {
            toast({ tone: "error", title: t("shell-server-failed", { name: ev.status.name, reason: ev.status.message ?? "" }).trim() });
          }
        }
      })
      .then((snap) => {
        if (!alive) return;
        setApprovals(snap.approvals);
        setServers(snap.servers);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [api, toast]);

  // The skill library, read again whenever the chat comes back into view (Settings ›
  // Skills can reload it). An empty library hides the picker; a failed read says so.
  useEffect(() => {
    if (view.kind !== "chat") return;
    let alive = true;
    api
      .listSkills()
      .then((s) => alive && setSkills(s))
      .catch((e: unknown) => alive && setError(t("shell-skills-load-failed", { reason: errorMessage(e) })));
    return () => {
      alive = false;
    };
  }, [api, view.kind]);

  useEffect(() => {
    void (async () => {
      try {
        setInfo(await api.appInfo());
      } catch (e) {
        setError(errorMessage(e));
      }
      await refreshCatalog();
      void refreshProjects();
      try {
        const list = await api.listConversations();
        setConversations(list);
        setListState({ kind: "ready" });
        await open(list[0]?.id ?? null, { keepView: true });
        // A link that started the app wins over opening the last chat.
        if (addLinkRef.current !== null) setView({ kind: "settings", route: { section: "models", tab: "device" } });
      } catch (e) {
        setListState({ kind: "error", message: errorMessage(e) });
      }
    })();
  }, [api, open, refreshCatalog, refreshProjects]);

  const say = useCallback((msg: string) => {
    // Clear first so the same words are announced again.
    setAnnounce("");
    window.setTimeout(() => setAnnounce(msg), 50);
  }, []);
  announceRef.current = say;

  // Reasoning can arrive in very many small pieces; they are joined and shown once a frame (or
  // within REASONING_WAIT_MS, whichever comes first: frames don't run while the window is hidden),
  // and always before whatever arrives next, so nothing is reordered (#1544).
  const heldReasoning = useRef<{ event: Extract<ChatEvent, { type: "reasoning_delta" }>; at: number } | null>(null);
  const reasoningFrame = useRef<number | null>(null);
  const reasoningTimer = useRef<number | null>(null);
  const cancelReasoningWait = useCallback(() => {
    if (reasoningFrame.current !== null) window.cancelAnimationFrame(reasoningFrame.current);
    if (reasoningTimer.current !== null) window.clearTimeout(reasoningTimer.current);
    reasoningFrame.current = null;
    reasoningTimer.current = null;
  }, []);
  const flushReasoning = useCallback(() => {
    cancelReasoningWait();
    const held = heldReasoning.current;
    heldReasoning.current = null;
    if (held !== null) dispatch({ kind: "event", event: held.event, at: held.at });
  }, [cancelReasoningWait]);
  useEffect(() => cancelReasoningWait, [cancelReasoningWait]);

  const onEvent = useCallback(
    (event: ChatEvent) => {
      if (event.type === "reasoning_delta") {
        const held = heldReasoning.current;
        if (held !== null && held.event.message_id !== event.message_id) flushReasoning();
        const now = heldReasoning.current;
        heldReasoning.current = {
          event: now === null ? event : { ...now.event, text: now.event.text + event.text },
          at: Date.now(),
        };
        if (reasoningFrame.current === null) {
          reasoningFrame.current = window.requestAnimationFrame(flushReasoning);
          reasoningTimer.current = window.setTimeout(flushReasoning, REASONING_WAIT_MS);
        }
        return;
      }
      flushReasoning();
      if (event.type === "artifact_changed") {
        liveVersions.note(event.artifact_id, event.version);
        if (event.conversation_id === openIdRef.current) {
          void refreshArtifacts(event.conversation_id, event.artifact_id);
          announceRef.current?.(`Artifact ${event.title}, version ${event.version}`);
        }
        return;
      }
      dispatch({ kind: "event", event, at: Date.now() });
      if (event.type === "done") noteAnswerSpeed(event.usage);
      if (event.type === "error") {
        if (event.recovery.some((r) => r.action === "new_chat")) {
          setNewChatFor((ids) => [...ids, event.message_id]);
        }
        const limit = event.recovery.find((r): r is RateLimit => r.action === "rate_limited");
        setRateLimited((m) => {
          const { [event.message_id]: _, ...rest } = m;
          return limit === undefined ? rest : { ...rest, [event.message_id]: { limit, at: Date.now() } };
        });
        const need = event.recovery.find((r) => r.action === "set_context_size");
        if (need !== undefined && need.action === "set_context_size") {
          setContextNeeded((m) => ({ ...m, [event.message_id]: need.model_ref }));
          setContextSaved((s) => s.filter((r) => r !== need.model_ref));
        }
      }
      if (event.type === "done" || event.type === "error") {
        const msg =
          event.type === "error"
            ? t("shell-announce-failed")
            : event.finish_reason === "cancelled"
              ? t("shell-announce-stopped")
              : t("shell-announce-complete");
        // Clear first so the same words are announced again for the next answer. Stop
        // everything announces its own result, once.
        setAnnounce("");
        if (!stoppingAll.current) window.setTimeout(() => setAnnounce(msg), 50);
        void refreshConversations();
        // The run's tool calls and results are stored now; show them as saved.
        const id = openIdRef.current;
        if (id !== null) {
          void api
            .listMessages(id)
            .then((messages) => {
              if (openIdRef.current === id && messages.some((m) => m.id === event.message_id)) {
                dispatch({ kind: "saved", conversationId: id, forId: event.message_id, messages });
              }
            })
            .catch((e: unknown) => {
              if (openIdRef.current === id) {
                setError(t("shell-answer-load-failed", { reason: errorMessage(e) }));
              }
            });
          void refreshUnknowns(id);
        }
      }
    },
    [api, refreshConversations, refreshUnknowns, refreshArtifacts, t, toast, flushReasoning],
  );

  const decide = useCallback(
    async (requestId: Id, d: ApprovalDecision) => {
      try {
        await api.respondApproval(requestId, d);
      } catch (e) {
        toast({ tone: "error", title: errorMessage(e) });
      }
      setApprovals((a) => a.filter((x) => x.request_id !== requestId));
    },
    [api, toast],
  );

  const resolveUnknown = useCallback(
    async (key: string, happened: boolean) => {
      try {
        await api.resolveUnknownOutcome(key, happened);
        toast({ tone: "success", title: happened ? t("shell-marked-done") : t("shell-marked-not-done") });
      } catch (e) {
        toast({ tone: "error", title: errorMessage(e) });
      }
      void refreshUnknowns(openIdRef.current);
    },
    [api, refreshUnknowns, t, toast],
  );

  const newChat = useCallback(() => {
    // A conversation row is created on the first message, so empty chats don't pile up.
    void open(null);
  }, [open]);

  // A level the chat's model doesn't have was dropped by the engine (#1578): the screen goes to Auto and says so.
  const sayThinkingDropped = useCallback(
    (level: ThinkingLevel, conversationId: Id | null, modelRef: string | null) => {
      if (conversationId === null || openIdRef.current === conversationId) {
        thinkingPicks.current += 1;
        setThinking(null);
      }
      const name = describeModel(modelRef, catalog)?.text ?? t("shell-this-model");
      toast({ tone: "info", title: t("shell-thinking-dropped", { level: LEVEL_WORDS[level], model: name }) });
    },
    [t, toast, catalog],
  );

  // The chat that is open and incognito is the one to delete when another is opened. Read from
  // the list too, so a chat opened from the sidebar is known.
  // Keyed on the id and the flag, not the object: a refreshed list must not arm a chat that was
  // just left while the next one is still loading.
  const activeIncognitoId = activeConversation?.incognito === true ? activeConversation.id : null;
  useEffect(() => {
    if (activeIncognitoId !== null) incognitoOpenRef.current = activeIncognitoId;
  }, [activeIncognitoId]);

  /** Makes an incognito chat now (it is deleted when left, so no empty ones pile up) and opens it. */
  const startIncognito = useCallback(async () => {
    let id: Id;
    try {
      id = (await api.createConversation(null, null, true)).id;
    } catch (e) {
      toast({ tone: "error", title: t("shell-incognito-start-failed", { reason: errorMessage(e) }) });
      return;
    }
    await refreshConversations();
    // `open` sees the incognito chat that is showing, if any, and deletes it: set after it starts.
    const opened = open(id);
    incognitoOpenRef.current = id;
    await opened;
  }, [api, open, refreshConversations, t, toast]);

  /** The sidebar button: the one-time note first, then the chat. */
  const newIncognito = useCallback(() => {
    if (catalog?.settings.incognito_intro_seen === true) void startIncognito();
    else {
      afterNoteRef.current = null;
      setIncognitoNote(true);
    }
  }, [catalog, startIncognito]);

  const confirmIncognitoNote = useCallback(async () => {
    // The person came to type: the dialog hands focus to the new chat's field, not back to the button.
    afterNoteRef.current = composerRef.current;
    setIncognitoNote(false);
    try {
      // Start from the stored settings, not this render's copy (another screen may have saved).
      const current = await api.getSettings();
      const saved = await api.updateSettings({ ...current, incognito_intro_seen: true });
      setCatalog((c) => (c === null ? c : { ...c, settings: saved }));
    } catch (e) {
      // The chat still starts; the note will show again, and that is said.
      toast({ tone: "error", title: t("shell-incognito-note-save-failed", { reason: errorMessage(e) }) });
    }
    void startIncognito();
  }, [api, startIncognito, t, toast]);

  const noteAnswerSkill = useCallback((turn: TurnStarted) => {
    const label = turn.skill;
    if (label !== null) setAnswerSkills((m) => ({ ...m, [turn.assistant_message.id]: label }));
    if (turn.grants_reset) toast({ tone: "info", title: t("shell-grants-reset") });
    if (turn.thinking_dropped !== undefined) {
      sayThinkingDropped(turn.thinking_dropped, turn.assistant_message.conversation_id, turn.assistant_message.model);
    }
  }, [t, toast, sayThinkingDropped]);

  const send = useCallback(
    async (text: string): Promise<boolean> => {
      setError(null);
      setConsent(null);
      dispatch({ kind: "sending" });
      let id = chat.conversationId;
      let created = false;
      try {
        if (id === null) {
          created = true;
          // The picked model is set when the chat is created, so one that can't answer
          // creates nothing (#944).
          const c = await api.createConversation(newChatProject, pendingModel);
          id = c.id;
          if (skill !== null) await api.setChatSkill(id, skill);
          const level = autoPicked ? null : startingLevel(thinking, catalog, pendingModel ?? chatModel(catalog, devFake));
          if (level !== null) await api.setChatThinking(id, level);
          setThinking(level);
          setAutoPicked(false);
          dispatch({ kind: "open", conversationId: id, messages: [] });
          dispatch({ kind: "sending" });
        }
        const turn = await api.sendMessage(id, text, onEvent);
        dispatch({ kind: "turn_started", conversationId: id, turn, at: Date.now() });
        noteAnswerSkill(turn);
        void refreshConversations();
        return true;
      } catch (e) {
        dispatch({ kind: "turn_failed" });
        if (id !== null) await showRunningOrFail(id, e, created);
        else failed(e);
        return false;
      }
    },
    [
      api,
      chat.conversationId,
      newChatProject,
      onEvent,
      refreshConversations,
      skill,
      noteAnswerSkill,
      pendingModel,
      thinking,
      autoPicked,
      catalog,
      devFake,
    ],
  );

  // The answer of each artifact's repair turn in flight, so the version a repair saves points at it.
  // Per artifact, so two pages never share one.
  const repairAnswers = useRef(new Map<Id, Id>());
  /**
   * One model turn for the app's repair of lines of a page, in the artifact's own chat (not whichever
   * chat is open now): the request is built by the app from the stored page, the turn has no tools
   * and none of the chat. Resolves with the answer's text when it finished, `null` when it did not,
   * and does not start when the person has left that chat.
   */
  const askRepair = useCallback(
    async (aid: Id, conversationId: Id, base: number, from: number, to: number, error: string, last: string | undefined): Promise<string | null> => {
      if (openIdRef.current !== conversationId) return null;
      setError(null);
      setConsent(null);
      dispatch({ kind: "sending" });
      repairAnswers.current.delete(aid);
      let acc = "";
      let settle: (v: string | null) => void = () => {};
      const answer = new Promise<string | null>((r) => (settle = r));
      const wrapped = (ev: ChatEvent) => {
        onEvent(ev);
        if (ev.type === "text_delta") acc += ev.text;
        else if (ev.type === "done") settle(ev.finish_reason === "stop" && ev.stop !== "length" ? acc : null);
        else if (ev.type === "error") settle(null);
      };
      try {
        const turn = await api.sendRepairMessage(conversationId, aid, base, from, to, error, last ?? null, wrapped);
        repairAnswers.current.set(aid, turn.assistant_message.id);
        dispatch({ kind: "turn_started", conversationId, turn, at: Date.now() });
        noteAnswerSkill(turn);
        void refreshConversations();
      } catch (e) {
        dispatch({ kind: "turn_failed" });
        failed(e);
        return null;
      }
      return answer;
    },
    [api, onEvent, refreshConversations, noteAnswerSkill],
  );

  /** The app's repair, saved in the artifact's own chat as a new version if the page is still at `base`; throws when it is not, or when the person has left that chat. */
  const saveRepair = useCallback(
    async (aid: Id, conversationId: Id, base: number, from: number, to: number, oldText: string, newText: string): Promise<void> => {
      if (openIdRef.current !== conversationId) throw new Error(t("shell-repair-left-chat"));
      const d = await api.saveArtifactRepair(conversationId, aid, base, from, to, oldText, newText, repairAnswers.current.get(aid) ?? null);
      setArtifactDetails((all) => ({ ...all, [d.id]: d }));
      setArtifacts((list) => list.map((a) => (a.id === d.id ? { ...a, latest_n: d.versions.at(-1)?.n ?? a.latest_n } : a)));
    },
    [api, t],
  );

  /** A click on an inline block: the engine sends the message built from the stored block. */
  const sendBlock = useCallback(
    async (messageId: Id, callId: string, action: BlockAction): Promise<boolean> => {
      const id = chat.conversationId;
      if (id === null) return false;
      setError(null);
      setConsent(null);
      dispatch({ kind: "sending" });
      try {
        const turn = await api.sendBlockAction(id, messageId, callId, action, onEvent);
        void api.listBlockSends(id).then((s) => {
          if (openIdRef.current === id) setSentBlocks(s);
        });
        dispatch({ kind: "turn_started", conversationId: id, turn, at: Date.now() });
        noteAnswerSkill(turn);
        void refreshConversations();
        return true;
      } catch (e) {
        dispatch({ kind: "turn_failed" });
        failed(e);
        return false;
      }
    },
    [api, chat.conversationId, onEvent, refreshConversations, noteAnswerSkill],
  );

  /** Starts a chat in a project from its home with the first message; false when it didn't start. */
  const startInProject = useCallback(
    async (projectId: Id, text: string): Promise<boolean> => {
      setError(null);
      setConsent(null);
      let id: Id;
      try {
        id = (await api.createConversation(projectId, null)).id;
      } catch (e) {
        toast({ tone: "error", title: t("shell-chat-start-failed", { reason: errorMessage(e) }) });
        return false;
      }
      await open(id);
      dispatch({ kind: "sending" });
      try {
        const turn = await api.sendMessage(id, text, onEvent);
        dispatch({ kind: "turn_started", conversationId: id, turn, at: Date.now() });
        noteAnswerSkill(turn);
        void refreshConversations();
        void refreshProjects();
        return true;
      } catch (e) {
        // The chat exists and is open with the reason; the message is in the box to send again.
        dispatch({ kind: "turn_failed" });
        failed(e);
        setDraft(text);
        void refreshConversations();
        void refreshProjects();
        return true;
      }
    },
    [api, onEvent, open, noteAnswerSkill, refreshConversations, refreshProjects, t, toast],
  );

  const togglePin = useCallback(
    /** Whether it worked: a page that moved focus ahead of the change needs to know. */
    async (kind: PinKind, id: Id, pinned: boolean, name: string): Promise<boolean> => {
      try {
        await api.setPinned(kind, id, pinned);
        setPins(await api.listPins());
        return true;
      } catch (e) {
        toast({ tone: "error", title: t(pinned ? "shell-pin-failed" : "shell-unpin-failed", { name, reason: errorMessage(e) }) });
        return false;
      }
    },
    [api, t, toast],
  );

  const togglePinChat = useCallback(
    (c: Conversation) => togglePin("chat", c.id, !pins.chats.includes(c.id), c.title),
    [togglePin, pins.chats],
  );

  const chooseSkill = useCallback(
    async (name: string | null) => {
      const id = chat.conversationId;
      const before = skill;
      setSkill(name);
      if (id === null) return;
      try {
        await api.setChatSkill(id, name);
      } catch (e) {
        if (openIdRef.current === id) setSkill(before);
        setError(errorMessage(e));
      }
    },
    [api, chat.conversationId, skill],
  );

  /** Answers again; with `model`, with that one for this answer only (the chat keeps its own). */
  const regenerate = useCallback(async (model?: string) => {
    const id = chat.conversationId;
    // One retry at a time: a second press while the first is starting does nothing. The ref
    // is set at once, so two presses inside one render (a double click) can't both pass.
    if (id === null || retrying.current || chat.awaiting || chat.streamingId !== null) return;
    retrying.current = true;
    setError(null);
    dispatch({ kind: "sending" });
    try {
      const turn = await api.regenerate(id, onEvent, model);
      dispatch({ kind: "turn_started", conversationId: id, turn, at: Date.now() });
      noteAnswerSkill(turn);
      // With versions off a model chosen for the retry becomes the chat's: the picker follows.
      if (model !== undefined) void refreshConversations();
      // With versions on the new answer is one more version: its "n of m" comes from the store.
      refreshVersions();
      void api.listMessages(id).then(
        (messages) => {
          dispatch({ kind: "versions", conversationId: id, messages });
          // The new answer is one more version: say which one is shown, as a switch does.
          const root = messages[messages.map((x) => x.role).lastIndexOf("user") + 1];
          if (openIdRef.current === id && root?.versions != null && root.versions.count > 1) {
            const name = root.model != null ? describeModel(root.model, catalog)?.text : undefined;
            say(`Answer ${root.versions.index} of ${root.versions.count}${name !== undefined ? `, ${name}` : ""}`);
          }
        },
        () => undefined, // The reload after the answer shows them too.
      );
    } catch (e) {
      dispatch({ kind: "turn_failed" });
      await showRunningOrFail(id, e);
      // A cloud model this chat's content has no consent for: once it is given, the retry runs.
      if (model !== undefined && isIpcError(e) && e.consent?.server_id != null) {
        setPendingRetry({ model, id });
        setConsentOpen(true);
      }
    } finally {
      retrying.current = false;
    }
  }, [api, chat.conversationId, chat.awaiting, chat.streamingId, onEvent, noteAnswerSkill, refreshVersions, refreshConversations, say, catalog]);

  /** Edits a sent message and answers it; null once started, or why it couldn't be saved. */
  const editMessage = useCallback(
    async (messageId: Id, text: string): Promise<string | null> => {
      const id = chat.conversationId;
      if (id === null) return t("shell-chat-not-open");
      setError(null);
      dispatch({ kind: "sending" });
      try {
        const turn = await api.editMessage(id, messageId, text, onEvent);
        dispatch({ kind: "turn_started", conversationId: id, turn, at: Date.now(), edited: messageId });
        noteAnswerSkill(turn);
        // What the edit did (a version, or a replacement) may differ from what was last read.
        refreshVersions();
        // The new version's "n of m" comes from the store.
        void api.listMessages(id).then(
          (messages) => dispatch({ kind: "versions", conversationId: id, messages }),
          () => undefined, // The reload after the answer shows them too.
        );
        return null;
      } catch (e) {
        dispatch({ kind: "turn_failed" });
        return errorMessage(e);
      }
    },
    [api, chat.conversationId, onEvent, noteAnswerSkill, refreshVersions, t],
  );

  /** Shows another version with its answers; its place once shown, or null. */
  const chooseVersion = useCallback(
    async (messageId: Id): Promise<(MessageVersions & { model: string | null }) | null> => {
      const id = chat.conversationId;
      if (id === null) return null;
      try {
        await api.chooseVersion(id, messageId);
        const messages = await api.listMessages(id);
        dispatch({ kind: "open", conversationId: id, messages, summary: chat.summary, at: Date.now() });
        const shown = messages.find((m) => m.id === messageId);
        return shown?.versions != null ? { ...shown.versions, model: shown.model } : null;
      } catch (e) {
        toast({ tone: "error", title: errorMessage(e) });
        return null;
      }
    },
    [api, chat.conversationId, chat.summary, toast],
  );

  // Stop everything (#1252): the toolbar button, ⇧⌘. / Ctrl+Shift+. and the Mac menu item.
  const stopAll = useStopEverything(api, chat.streamingId, stoppingAll);
  const openPlan = useCallback(() => setView({ kind: "settings", route: { section: "plan" } }), []);
  usePlanReminder(api, openPlan, chat.streamingId !== null);
  // After Stop everything the button is gone: focus goes back to the message box when it
  // was on the button.
  const stopAllAndFocus = useCallback(async () => {
    const onButton = document.activeElement?.closest(".stop-everything") != null;
    await stopAll.stop();
    if (onButton) composerRef.current?.focus();
  }, [stopAll.stop]);
  const stopAllRef = useRef(stopAllAndFocus);
  stopAllRef.current = stopAllAndFocus;
  useEffect(() => {
    api.stopEverythingWatch(() => void stopAllRef.current()).catch(() => {
      // Without it only the Mac menu item is lost; the button and the keys still work.
    });
  }, [api]);

  // Stop by conversation, so ⌘. also works between Send and the reply that names the
  // assistant message.
  const stop = useCallback(async () => {
    if (chat.conversationId !== null) await api.stopGeneration(chat.conversationId);
  }, [api, chat.conversationId]);

  // Export chat…: the host asks where, so the page never holds a path. A refusal (an answer
  // still being written) is thrown to the menu, which says "Couldn't export the chat" with the
  // reason; closing the folder dialog says nothing.
  const exportChat = useCallback(
    async (c: Conversation) => {
      const r = await api.exportChat(c.id);
      if (r.status === "cancelled") return;
      const saved = t(r.made_safe ? "shell-export-saved-safe" : "shell-export-saved", {
        title: c.title,
        place: r.place ?? t("shell-export-place-unknown"),
      });
      // An artifact left out is said, with where to read which: nothing is dropped quietly.
      if (r.skipped > 0) {
        toast({
          tone: "warning",
          title: t("shell-export-skipped", { saved, count: r.skipped, shown: t.num(r.skipped) }),
          duration: 12_000,
        });
        return;
      }
      toast({ tone: "success", title: saved });
    },
    [api, t, toast],
  );

  // Delete acts at once (soft delete in the store) and offers Undo for 10 s; the store
  // purges deleted chats on the next start.
  const remove = useCallback(
    async (c: Conversation) => {
      try {
        // An incognito chat goes for good: there is nothing to restore.
        if (c.incognito) {
          if (incognitoOpenRef.current === c.id) incognitoOpenRef.current = null;
          incognitoLeftRef.current.delete(c.id);
          await api.discardIncognitoChat(c.id);
        } else await api.deleteConversation(c.id);
      } catch (e) {
        toast({ tone: "error", title: t("shell-chat-delete-failed", { reason: errorMessage(e) }) });
        return;
      }
      // A failed reload shows the list's error with Retry; no guessed list stands in (#141).
      let next: Id | null = null;
      try {
        const list = await api.listConversations();
        setConversations(list);
        setListState({ kind: "ready" });
        next = list[0]?.id ?? null;
      } catch (e) {
        setListState({ kind: "error", message: errorMessage(e) });
      }
      if (c.id === chat.conversationId) void open(next, { keepView: view.kind === "project" });
      if (c.incognito) {
        toast({ tone: "info", title: t("shell-incognito-deleted") });
        return;
      }
      toast({
        tone: "info",
        title: t("shell-chat-deleted", { title: c.title }),
        duration: 10_000,
        action: {
          label: t("shell-undo"),
          onAction: () => {
            void api
              .restoreConversation(c.id)
              .then(refreshConversations)
              .catch((e: unknown) => toast({ tone: "error", title: t("shell-chat-restore-failed", { reason: errorMessage(e) }) }));
          },
        },
      });
    },
    [api, chat.conversationId, open, refreshConversations, t, toast, view.kind],
  );

  // Move the open chat into a project or out of one (#136). A chat not created yet just
  // remembers where it will start. Undo moves it back.
  const moveChat = useCallback(
    async (projectId: Id | null, conversationId: Id | null = chat.conversationId) => {
      const id = conversationId;
      if (id === null) {
        setNewChatProject(projectId);
        return;
      }
      const nameOf = (pid: Id | null) => projects.find((x) => x.id === pid)?.name ?? "";
      const move = async (to: Id | null) => {
        const before = await api.moveConversation(id, to);
        await Promise.all([refreshConversations(), refreshProjects()]);
        return before;
      };
      let before: Id | null;
      try {
        before = await move(projectId);
      } catch (e) {
        toast({ tone: "error", title: t("shell-chat-move-failed", { reason: errorMessage(e) }) });
        return;
      }
      toast({
        tone: "info",
        title: projectId === null ? t("shell-chat-removed-from", { project: nameOf(before) }) : t("shell-chat-moved-to", { project: nameOf(projectId) }),
        duration: 10_000,
        action: {
          label: t("shell-undo"),
          onAction: () => {
            void move(before).catch((e: unknown) =>
              toast({ tone: "error", title: t("shell-chat-move-back-failed", { reason: errorMessage(e) }) }),
            );
          },
        },
      });
    },
    [api, chat.conversationId, projects, refreshConversations, refreshProjects, t, toast],
  );

  // Rename from the sidebar menu (#166). Rejects so the row keeps the typed text and shows
  // why; nothing else changes on failure.
  const renameChat = useCallback(
    async (c: Conversation, title: string) => {
      await api.renameConversation(c.id, title);
      await refreshConversations();
    },
    [api, refreshConversations],
  );

  // "New project…" in the chat menu: the chat (or a new chat, `null`) moves into the project
  // once it is created (ChatMenu). The target travels with the view (see `View`).
  const newProjectFor = useCallback((conversationId: Id | null) => {
    setView({ kind: "project", id: "new", into: conversationId });
  }, []);

  const projectCreated = useCallback(
    async (p: Project, into: Id | null | undefined) => {
      await refreshProjects();
      if (into === null) {
        // A chat with nothing sent yet starts in the new project.
        setNewChatProject(p.id);
        setView({ kind: "chat" });
        return;
      }
      if (into !== undefined) {
        try {
          const before = await api.moveConversation(into, p.id);
          toast({
            tone: "info",
            title: t("shell-chat-moved-to", { project: p.name }),
            duration: 10_000,
            action: {
              label: t("shell-undo"),
              onAction: () => {
                void api
                  .moveConversation(into, before)
                  .then(() => Promise.all([refreshConversations(), refreshProjects()]))
                  .catch((e: unknown) => toast({ tone: "error", title: t("shell-chat-move-back-failed", { reason: errorMessage(e) }) }));
              },
            },
          });
        } catch (e) {
          toast({ tone: "error", title: t("shell-chat-move-failed", { reason: errorMessage(e) }) });
        }
        // The lists show their own load errors; a failed refresh isn't a failed move.
        await Promise.all([refreshConversations(), refreshProjects()]);
      }
      setView({ kind: "project", id: p.id });
    },
    [api, refreshConversations, refreshProjects, t, toast],
  );

  const projectSaved = useCallback((p: Project) => {
    setProjects((list) => list.map((x) => (x.id === p.id ? { ...x, ...p } : x)));
  }, []);

  // Delete acts at once (soft delete of the project, its chats and files) and offers Undo
  // for 10 s, like chats; the store purges them on the next start.
  const removeProject = useCallback(
    async (p: ProjectSummary) => {
      let chats: number;
      try {
        chats = await api.deleteProject(p.id);
      } catch (e) {
        toast({ tone: "error", title: t("shell-project-delete-failed", { reason: errorMessage(e) }) });
        return;
      }
      void refreshProjects();
      // A failed reload shows the list's error with Retry; no guessed list stands in for it.
      let next: Id | null = null;
      try {
        const list = await api.listConversations();
        setConversations(list);
        setListState({ kind: "ready" });
        next = list[0]?.id ?? null;
      } catch (e) {
        setListState({ kind: "error", message: errorMessage(e) });
      }
      const openGone = chatProjectId === p.id;
      if (openGone || view.kind === "project")
        void open(openGone ? next : chat.conversationId, { keepView: view.kind === "projects" });
      toast({
        tone: "info",
        title:
          chats === 0
            ? t("shell-project-deleted", { name: p.name })
            : t("shell-project-deleted-chats", { name: p.name, count: chats, shown: t.num(chats) }),
        duration: 10_000,
        // Unsaved edits to the name and instructions stay until the undo window closes, so Undo
        // brings them back with the project.
        onExpire: () => setProjectDrafts(({ [p.id]: _gone, ...rest }) => rest),
        action: {
          label: t("shell-undo"),
          onAction: () => {
            void api
              .restoreProject(p.id)
              .then(() => Promise.all([refreshProjects(), refreshConversations()]))
              .catch((e: unknown) => {
                // Nothing came back, so the kept edits have no project to return to.
                setProjectDrafts(({ [p.id]: _gone, ...rest }) => rest);
                toast({ tone: "error", title: t("shell-project-restore-failed", { reason: errorMessage(e) }) });
              });
          },
        },
      });
    },
    [api, chat.conversationId, chatProjectId, open, refreshConversations, refreshProjects, t, toast, view.kind],
  );

  const copyLastAnswer = useCallback(() => {
    const last = [...chat.messages].reverse().find((m) => m.role === "assistant");
    if (last === undefined) return;
    void navigator.clipboard
      ?.writeText(messageText(last))
      .then(() => toast({ tone: "success", title: t("shell-answer-copied") }));
  }, [chat.messages, t, toast]);

  const toggleSidebar = useCallback(() => {
    setSidebarOpen((v) => {
      writePref("dn.sidebar", !v);
      return !v;
    });
  }, []);

  const frameUrl = useMemo(() => artifactFrameUrl(), []);

  // Opening an artifact adds its tab, or shows the one that is open; the others stay.
  // A deliberate Open (the card, a tab) also gives the page the keyboard; the model's own changes never do.
  const [focusRequest, setFocusRequest] = useState<{ n: number; id: Id | null }>({ n: 0, id: null });
  const openArtifactById = useCallback((aid: Id) => {
    setFocusRequest((r) => ({ n: r.n + 1, id: aid }));
    const chatId = openIdRef.current;
    if (chatId !== null) setTabsByChat((m) => ({ ...m, [chatId]: addTab(m[chatId] ?? [], aid) }));
    setArtifactOpened(true);
    setOpenArtifact(aid);
    setArtifactsOpen(true);
    writePref("dn.artifacts", true);
  }, []);

  const openTabs = useMemo(() => {
    const tabs = chat.conversationId === null ? undefined : tabsByChat[chat.conversationId];
    return (tabs ?? []).filter((t) => artifacts.some((a) => a.id === t));
  }, [chat.conversationId, tabsByChat, artifacts]);

  // Closing the last tab closes the pane.
  const closeArtifactTab = useCallback(
    (aid: Id) => {
      // The chat `openTabs` belongs to: during a switch, the chat being opened has no tabs here yet.
      const chatId = chat.conversationId;
      if (chatId === null) return;
      const r = closeTab(openTabs, openArtifact, aid);
      setTabsByChat((m) => ({ ...m, [chatId]: r.tabs }));
      setOpenArtifact(r.active);
      if (r.tabs.length === 0) {
        setArtifactsOpen(false);
        writePref("dn.artifacts", false);
      }
    },
    [chat.conversationId, openTabs, openArtifact],
  );

  // From the Artifacts page: the artifact's chat, with it shown in the pane. Opening a chat
  // clears the pane's choice first (synchronously), so the choice made after it is kept.
  const openArtifactIn = useCallback(
    (cid: Id, aid: Id) => {
      void open(cid);
      openArtifactById(aid);
    },
    [open, openArtifactById],
  );
  // ⌘W on a Mac comes from the menu (menu.rs), because the menu takes the key before the page:
  // it closes the artifact tab that has the focus, as a browser does, and otherwise the window.
  const closeRequest = () => {
    const inPane = document.activeElement?.closest("aside.artifacts") != null;
    if (showArtifacts && inPane && openArtifact !== null) {
      closeArtifactTab(openArtifact);
    } else {
      api.closeWindow().catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
    }
  };
  const closeRequestRef = useRef(closeRequest);
  closeRequestRef.current = closeRequest;
  useEffect(() => {
    api.closeWindowWatch(() => closeRequestRef.current()).catch((e: unknown) => {
      // Without it the menu closes the window itself, so an artifact tab isn't closed by ⌘W.
      console.error("couldn't watch the Close Window menu item", e);
    });
  }, [api]);

  const restoreArtifact = useCallback(
    async (aid: Id, n: number) => {
      const id = openIdRef.current;
      if (id === null) return;
      try {
        const d = await api.rollbackArtifact(id, aid, n);
        setArtifactDetails((all) => ({ ...all, [d.id]: d }));
        setArtifacts((list) => list.map((a) => (a.id === d.id ? { ...a, latest_n: d.versions.at(-1)?.n ?? a.latest_n } : a)));
        toast({ tone: "success", title: t("shell-version-restored", { from: String(n), to: String(d.versions.at(-1)?.n ?? "") }) });
      } catch (e) {
        toast({ tone: "error", title: errorMessage(e) });
      }
    },
    [api, t, toast],
  );

  const toggleArtifacts = useCallback(() => {
    setArtifactsOpen((v) => {
      writePref("dn.artifacts", !v);
      return !v;
    });
  }, []);

  // Opens Search (the row or ⌘K), not on top of another dialog, and remembers where focus was.
  const openSearch = useCallback(() => {
    if (document.querySelector('[role="dialog"], [role="alertdialog"]') !== null) return;
    searchReturn.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setSearchOpen(true);
  }, []);

  // Closes Search. If what had focus before has left the page meanwhile (the sidebar was
  // collapsed), focus goes to the message field instead of being lost.
  const closeSearch = useCallback(() => {
    if (searchReturn.current?.isConnected === false) searchReturn.current = composerRef.current;
    setSearchOpen(false);
  }, []);

  // Global shortcuts (design-system §7).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const m = isMac ? e.metaKey : e.ctrlKey;
      if (!m) return;
      const k = e.key.toLowerCase();
      if (e.shiftKey && e.code === "Period") {
        e.preventDefault();
        void stopAllRef.current();
      } else if (k === "n" && !e.shiftKey) {
        e.preventDefault();
        newChat();
      } else if (k === "k" && !e.shiftKey) {
        e.preventDefault();
        if (e.repeat) return;
        if (!searchOpenRef.current) openSearch();
        // A key reported by an artifact frame only opens Search; it can't close it under the person.
        else if (!frameKeyEvents.has(e)) closeSearch();
      } else if (k === ",") {
        e.preventDefault();
        setView({ kind: "settings", route: lastSettingsRoute() });
      } else if (k === ".") {
        e.preventDefault();
        void stop();
      } else if (k === "\\") {
        e.preventDefault();
        toggleSidebar();
      } else if (k === "c" && e.shiftKey) {
        e.preventDefault();
        copyLastAnswer();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [copyLastAnswer, newChat, openSearch, closeSearch, stop, toggleSidebar]);

  // Opens a Settings page; with no route, the one the user had open last (#174).
  const goSettings = (route: SettingsRoute = lastSettingsRoute()) => setView({ kind: "settings", route });
  // Artifacts belong to the open chat. Settings and project pages get the full width; the
  // pane comes back as it was when a chat is shown again.
  const showArtifacts = artifactsOpen && view.kind === "chat";
  const otherApprovals = approvals.filter(
    (a) => a.scope.startsWith("conv:") && (view.kind !== "chat" || a.scope !== `conv:${chat.conversationId ?? ""}`),
  );
  const model = chatModel(catalog, devFake);
  const presets = usePresets(api);
  // The model this chat answers with: its own, or for a chat not created yet, the one picked
  // for it or the Chat slot's.
  const chatModelRef =
    chat.conversationId === null ? (pendingModel ?? model) : (activeConversation?.model ?? model);
  const pickModel = async (ref: string, id: Id | null = chat.conversationId) => {
    const name = describeModel(ref, catalog)?.text ?? ref;
    try {
      if (id === null) {
        setPendingModel(ref);
        // A chat that isn't made yet holds its pick on screen only: a level the new model lacks goes now.
        if (thinking !== null && !levelsFor(catalog, ref).includes(thinking)) {
          sayThinkingDropped(thinking, null, ref);
        }
      } else {
        // The engine drops a level the new model doesn't have, in the same step as the switch.
        const r = await api.setChatModel(id, ref);
        await refreshConversations();
        if (r.grants_reset) toast({ tone: "info", title: t("shell-grants-reset") });
        if (r.thinking_dropped !== undefined) sayThinkingDropped(r.thinking_dropped, id, ref);
      }
      setError(null);
      setConsent(null);
      setAnnounce(t("shell-announce-switched", { name }));
    } catch (e) {
      failed(e);
      if (isIpcError(e) && e.consent?.server_id != null) {
        setPendingSwitch({ ref, id });
        setConsentOpen(true);
      }
    }
  };
  // The chat's thinking level (#1548): saved with the chat, used from the next answer on. A chat that
  // isn't made yet keeps it until it is.
  const modelLevels = levelsFor(catalog, chatModelRef);
  const shownLevel = effectiveLevel(
    thinking,
    chat.conversationId === null && !autoPicked ? (catalog?.settings.default_thinking ?? null) : null,
    modelLevels,
  );
  const chooseThinking = async (level: ThinkingLevel | null) => {
    const id = chat.conversationId;
    const before = thinking;
    const pick = (thinkingPicks.current += 1);
    setThinking(level);
    setAnnounce(
      t("shell-announce-thinking", { level: level === null ? t("shell-thinking-auto") : wordFor(level, modelLevels) }),
    );
    if (id === null) {
      setAutoPicked(level === null);
      return;
    }
    try {
      await api.setChatThinking(id, level);
    } catch (e) {
      // Back only if no newer pick or switch has changed it since.
      if (openIdRef.current === id && thinkingPicks.current === pick) setThinking(before);
      setError(t("shell-thinking-save-failed", { reason: errorMessage(e) }));
    }
  };
  // The saved level can't be read: Auto clears it, so the chat can be sent again.
  const resetThinking = async () => {
    const id = chat.conversationId;
    if (id === null) return;
    try {
      await api.setChatThinking(id, null);
      if (openIdRef.current === id) {
        thinkingPicks.current += 1;
        setThinking(null);
        setThinkingStuck(false);
        setError(null);
      }
    } catch (e) {
      setError(t("shell-thinking-reset-failed", { reason: errorMessage(e) }));
    }
  };
  // "Use for new chats" in the chat's model picker: the New chats slot gets this model.
  const setTaskModel = async (slot: "chat" | "fast", ref: string, done: string, failed: (reason: string) => string) => {
    try {
      // Start from the stored settings, not this render's copy (another screen may have saved).
      const current = await api.getSettings();
      await api.updateSettings({ ...current, slots: { ...current.slots, [slot]: ref } });
      // Reload: the catalog's chat_model (the picker's default marker) follows the slot.
      setCatalog(await api.listModels());
      toast({ tone: "success", title: done });
    } catch (e) {
      toast({ tone: "error", title: failed(errorMessage(e)) });
    }
  };
  const setNewChatsModel = (ref: string) =>
    setTaskModel("chat", ref, t("shell-new-chats-model-set"), (reason) => t("shell-new-chats-model-failed", { reason }));
  // "Use for background jobs" in the chat's model picker (ModelTasks, #1667).
  const setBackgroundModel = (ref: string) =>
    setTaskModel("fast", ref, t("shell-background-model-set"), (reason) => t("shell-background-model-failed", { reason }));
  // The consent dialog finishes a switch with the latest pickModel (this chat, not the one
  // open when the dialog last rendered).
  pickModelRef.current = pickModel;
  // Models of this chat's answers that hit a provider's limit, with when it resets.
  const limited: Record<string, string> = {};
  for (const [mid, r] of Object.entries(rateLimited)) {
    const ref = chat.messages.find((m) => m.id === mid)?.model;
    const at = resetAt(r.limit, r.at);
    if (ref != null && at !== null && at > Date.now()) {
      limited[ref] = new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    }
  }
  // A chat created by attaching files (#370) opens like one created by its first message.
  const adoptAttachedChat = useCallback(
    async (id: Id) => {
      if (skill !== null) await api.setChatSkill(id, skill);
      const level = autoPicked ? null : startingLevel(thinking, catalog, pendingModel ?? chatModel(catalog, devFake));
      if (level !== null) await api.setChatThinking(id, level);
      setThinking(level);
      setAutoPicked(false);
      // Set when add_chat_files created the chat (#944).
      setPendingModel(null);
      dispatch({ kind: "open", conversationId: id, messages: [] });
      void refreshConversations();
    },
    [api, skill, thinking, autoPicked, catalog, devFake, pendingModel, refreshConversations],
  );
  const attachments = useChatFiles({
    api,
    conversationId: chat.conversationId,
    projectId: newChatProject,
    model: pendingModel,
    provider: providerName(chatModelRef, catalog),
    toast,
    onCreated: adoptAttachedChat,
    focusComposer: () => composerRef.current?.focus(),
  });
  useEffect(() => {
    const load = () =>
      api
        .addonViews()
        .then(setAddonViews)
        .catch(() => setAddonViews([]));
    load();
    api.addonsWatch(load).catch(() => undefined);
    api
      .addonViewsWatch((addon, v) =>
        setViewTicks((ticks) => ({ ...ticks, [`${addon}/${v}`]: (ticks[`${addon}/${v}`] ?? 0) + 1 })),
      )
      .catch(() => undefined);
  }, [api]);
  const openProject =
    view.kind === "project" && view.id !== "new" ? projects.find((p) => p.id === view.id) : undefined;
  const chatTitle = activeConversation?.title ?? t("shell-new-chat");
  const openAddonView =
    view.kind === "addon" ? addonViews.find((v) => v.addon === view.addon && v.view === view.view) : undefined;
  const title =
    view.kind === "settings"
      ? t("shell-title-settings")
      : view.kind === "addon"
        ? (openAddonView?.title ?? t("shell-title-addon"))
      : view.kind === "projects"
        ? t("shell-title-projects")
      : view.kind === "artifacts"
        ? t("shell-title-artifacts")
      : view.kind === "project"
        ? view.settings !== undefined && openProject !== undefined
          ? t("shell-title-project-settings", { name: openProject.name })
          : (openProject?.name ?? t("shell-title-new-project"))
        : chatProject !== undefined
          ? t("shell-title-project-chat", { project: chatProject.name, chat: chatTitle })
          : chatTitle;

  const tourScreen = `${view.kind === "settings" ? `settings:${view.route.section}:${view.route.tab ?? ""}` : view.kind}:${sidebarOpen}:${tourFacts.hasArtifact}`;

  return (
    <TourProvider
      api={api}
      facts={tourFacts}
      suppressed={approvals.length > 0}
      screen={tourScreen}
      refresh={() => void refreshCatalog()}
      show={showForTour}
    >
    <div
      className={`app${sidebarOpen ? "" : " sidebar-collapsed"}${showArtifacts ? " artifacts-open" : ""}${isMac ? " os-mac" : ""}`}
    >
      <header className="titlebar" data-tauri-drag-region {...titlebarDoubleClick}>
        <div className="titlebar-start" data-tauri-drag-region>
          <IconButton
            label={sidebarOpen ? t("shell-hide-sidebar") : t("shell-show-sidebar")}
            shortcut={`${mod}\\`}
            onClick={toggleSidebar}
          >
            <PanelLeft {...ICON} aria-hidden="true" />
          </IconButton>
        </div>
        <div className="titlebar-main" data-tauri-drag-region>
          {view.kind === "chat" ? (
            <ChatTitle
              title={chatTitle}
              project={chatProject}
              projects={projects}
              saved={activeConversation !== undefined}
              incognito={activeConversation?.incognito}
              onOpenProject={(id) => setView({ kind: "project", id })}
              onRename={(t) => (activeConversation === undefined ? Promise.resolve() : renameChat(activeConversation, t))}
              onMove={(pid) => moveChat(pid)}
              onNewProject={() => newProjectFor(chat.conversationId)}
              onExport={() => (activeConversation === undefined ? Promise.resolve() : exportChat(activeConversation))}
              onDelete={() => {
                if (activeConversation !== undefined) void remove(activeConversation);
              }}
              pinned={chat.conversationId !== null && pins.chats.includes(chat.conversationId)}
              onTogglePin={() => {
                if (activeConversation !== undefined) void togglePinChat(activeConversation);
              }}
            />
          ) : (
            <div className="titlebar-title" data-tauri-drag-region>
              {title}
            </div>
          )}
          <div className="titlebar-chip">
            <StopEverythingButton
              running={stopAll.running}
              stopping={stopAll.stopping}
              onStop={() => void stopAllAndFocus()}
              shortcut={isMac ? "⇧⌘." : "Ctrl+Shift+."}
            />
            {view.kind === "chat" && (
              <ChatModelPicker
                catalog={catalog}
                presets={presets}
                model={chatModelRef}
                defaultModel={model}
                backgroundModel={catalog?.settings.slots["fast"] || null}
                streaming={chat.streamingId !== null || chat.awaiting}
                limited={limited}
                open={pickerOpen}
                onOpenChange={setPickerOpen}
                onPick={(ref) => void pickModel(ref)}
                onSetDefault={(ref) => void setNewChatsModel(ref)}
                onSetBackground={(ref) => void setBackgroundModel(ref)}
                onSetUp={() => goSettings({ section: "models", tab: "providers" })}
              />
            )}
            {view.kind === "chat" && (
              <ThinkingPicker
                levels={modelLevels}
                value={shownLevel}
                streaming={chat.streamingId !== null || chat.awaiting}
                alwaysOn={alwaysThinks(catalog, chatModelRef)}
                onPick={(l) => void chooseThinking(l)}
              />
            )}
            {devFake && model === "local:dev-fake" && <Badge tone="warning">{t("shell-dev-build")}</Badge>}
          </div>
        </div>
        <div className="titlebar-end" data-tauri-drag-region>
          {view.kind === "chat" && (
            <IconButton
              label={artifactsOpen ? t("shell-hide-artifacts") : t("shell-show-artifacts")}
              onClick={toggleArtifacts}
              aria-pressed={artifactsOpen}
            >
              <PanelRight {...ICON} aria-hidden="true" />
            </IconButton>
          )}
        </div>
      </header>
      {sidebarOpen && (
        <Sidebar
          conversations={conversations}
          state={listState}
          activeId={view.kind === "chat" ? chat.conversationId : null}
          projects={projects}
          projectsState={projectsState}
          pinnedProjects={pins.projects}
          pinnedChats={pins.chats}
          onTogglePinChat={togglePinChat}
          activeProject={view.kind === "project" ? view.id : null}
          projectsOpen={view.kind === "projects"}
          onSearch={openSearch}
          onOpenProjects={() => setView({ kind: "projects" })}
          artifactsOpen={view.kind === "artifacts"}
          onOpenArtifacts={() => setView({ kind: "artifacts" })}
          onOpenProject={(id) => setView({ kind: "project", id })}
          onRetryProjects={() => void refreshProjects()}
          addonViews={addonViews.filter((v) => v.placement === "sidebar")}
          activeAddonView={view.kind === "addon" ? view : null}
          onOpenAddonView={(addon, v) => setView({ kind: "addon", addon, view: v })}
          settingsOpen={view.kind === "settings"}
          onNew={newChat}
          onNewIncognito={newIncognito}
          onOpen={(id) => void open(id)}
          onDelete={(c) => void remove(c)}
          onExport={exportChat}
          onMove={(c, pid) => moveChat(pid, c.id)}
          onRename={renameChat}
          onNewProject={(c) => newProjectFor(c.id)}
          onRetry={() => void refreshConversations()}
          onSettings={goSettings}
        />
      )}
      <SearchDialog
        open={searchOpen}
        onOpenChange={(o) => (o ? setSearchOpen(true) : closeSearch())}
        conversations={conversations}
        projects={projects}
        returnFocusTo={searchReturn}
        searchMessages={api.searchMessages}
        // A chosen result moves to a new view, which takes the focus itself (the dialog gives none back).
        onOpenChat={(id) => void open(id)}
        onOpenMessage={(chat, message, query) => {
          void open(chat);
          setFoundMessage({ chat, message, query });
        }}
        onOpenProject={(id) => setView({ kind: "project", id })}
      />
      <main className="main">
        {startNotice?.kind === "not_encrypted" && noticeOpen && (
          <div className="approval-elsewhere" data-testid="start-notice">
            <InlineMessage
              tone="warning"
              action={
                <StartActions api={api} details={startNotice.details}>
                  <Button size="sm" variant="ghost" onClick={() => setNoticeOpen(false)}>
                    {t("shell-dismiss")}
                  </Button>
                </StartActions>
              }
            >
              {startNotice.reason === "encryption_failed" ? t("shell-start-encryption-failed") : t("shell-start-no-password-store")}
            </InlineMessage>
          </div>
        )}
        {info?.agent_error != null && (
          <div className="approval-elsewhere" data-testid="agent-error">
            <InlineMessage
              tone="error"
              action={
                <Button size="sm" onClick={() => void report("problem", null)}>
                  {t("shell-report-problem")}
                </Button>
              }
            >
              {t("shell-agent-error", { reason: info.agent_error })}
            </InlineMessage>
          </div>
        )}
        {/* Over the chat only: Settings › Models shows its own error with Retry. */}
        {catalogError !== null && view.kind === "chat" && (
          <div className="approval-elsewhere" data-testid="catalog-error">
            <InlineMessage
              tone="error"
              action={
                <Button size="sm" onClick={() => void refreshCatalog()}>
                  {t("shell-retry")}
                </Button>
              }
            >
              {t("shell-models-load-failed", { reason: catalogError })}
            </InlineMessage>
          </div>
        )}
        {otherApprovals.length > 0 && (
          <div className="approval-elsewhere" role="status">
            <InlineMessage
              tone="warning"
              action={
                <Button size="sm" onClick={() => void open(otherApprovals[0]?.scope.slice(5) ?? null)}>
                  {t("shell-open-chat")}
                </Button>
              }
            >
              {t("shell-approval-elsewhere")}
            </InlineMessage>
          </div>
        )}
        {updateNotice && launchUpdate?.status === "available" && (
          <div className="approval-elsewhere" data-testid="update-notice">
            <InlineMessage
              tone="info"
              action={
                <span className="update-offer-actions">
                  <Button
                    size="sm"
                    onClick={() => {
                      setUpdateNotice(false);
                      setRevealUpdates(true);
                      setView({ kind: "settings", route: { section: "about" } });
                    }}
                  >
                    {t("shell-view-update")}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setUpdateNotice(false)}>
                    {t("shell-dismiss")}
                  </Button>
                </span>
              }
            >
              {t("shell-update-available", { version: launchUpdate.version })}
            </InlineMessage>
          </div>
        )}
        {consent !== null && (
          <CloudConsentDialog
            api={api}
            serverId={consent.server_id}
            service={consent.name}
            open={consentOpen}
            onOpenChange={setConsentOpen}
            onAnswered={(allowed) => {
              const switching = pendingSwitch;
              const retrying = pendingRetry;
              setPendingSwitch(null);
              setPendingRetry(null);
              if (allowed && retrying !== null) {
                // Only in the chat it was asked for: another one may be open by now.
                if (retrying.id === chat.conversationId) {
                  setConsent(null);
                  setError(null);
                  void regenerate(retrying.model);
                }
                return;
              }
              if (allowed && switching !== null) {
                void pickModelRef.current(switching.ref, switching.id);
                return;
              }
              if (allowed) {
                setConsent(null);
                setError(null);
                requestAnimationFrame(() => composerRef.current?.focus());
              }
            }}
          />
        )}
        {view.kind === "chat" && activeConversation?.incognito === true && (
          <section className="incognito-banner" aria-label={t("shell-incognito-label")} data-testid="incognito-banner">
            <InlineMessage tone="info">{t("shell-incognito-banner")}</InlineMessage>
          </section>
        )}
        <ConfirmDialog
          open={incognitoNote}
          onOpenChange={setIncognitoNote}
          title={t("shell-incognito-note-title")}
          confirmLabel={t("shell-incognito-note-confirm")}
          confirmVariant="primary"
          returnFocusTo={afterNoteRef}
          onConfirm={() => void confirmIncognitoNote()}
        >
          <p>{t("shell-incognito-note-deleted")}</p>
          <p>{t("shell-incognito-note-memory")}</p>
          <p>{t("shell-incognito-note-model")}</p>
        </ConfirmDialog>
        {view.kind === "chat" ? (
          <PictureLoader.Provider value={api.chatPicture}>
            <ChatView
              state={chat}
              found={foundMessage}
              onFoundClear={() => setFoundMessage(null)}
              onFoundGone={() => {
                setFoundMessage(null);
                toast({ tone: "info", title: t("shell-message-gone") });
              }}
              loading={loadingMessages}
              ready={chatReady}
              catalog={catalog}
              title={activeConversation?.title ?? t("shell-new-chat")}
              model={chatModelRef}
              error={error}
              consent={consent}
              modelGone={modelGone}
              thinkingStuck={thinkingStuck}
              onResetThinking={() => void resetThinking()}
              onAllowConsent={() => setConsentOpen(true)}
              onChooseLocal={() => goSettings({ section: "models", tab: "device" })}
              composerRef={composerRef}
              voiceApi={api}
              onSend={(text) => {
                autoRepairs.reset(); // the person spoke: automatic artifact repairs count afresh
                return send(text);
              }}
              onBlockAction={sendBlock}
              sentBlocks={sentBlocks}
              onStop={() => void stop()}
              onRegenerate={() => void regenerate()}
              retryGroups={catalog === null ? undefined : pickerGroups(catalog, presets)}
              onRetryWith={(ref) => void regenerate(ref)}
              versions={chatVersions}
              onEditMessage={editMessage}
              onChooseVersion={chooseVersion}
              onRemoveDevice={(d) => setView({ kind: "settings", route: { section: "node", remove: d.id } })}
              onManageDevices={() => setView({ kind: "settings", route: { section: "node" } })}
              onEditStart={refreshVersions}
              contextNeeded={contextNeeded}
              rateLimited={rateLimited}
              newChatFor={newChatFor}
              onNewChat={() => newChat()}
              contextSaved={contextSaved}
              onSetContextSize={(ref) =>
                goSettings({
                  section: "models",
                  tab: ref.startsWith("remote:") ? "servers" : "providers",
                  focus: ref,
                })
              }
              onConnect={() => goSettings({ section: "models", tab: "device" })}
              onChooseModel={() => setPickerOpen(true)}
              onKeychain={() => goSettings({ section: "models", tab: "providers" })}
              approvals={approvals.filter((a) => a.scope === `conv:${chat.conversationId ?? ""}`)}
              onDecide={decide}
              unknowns={unknowns}
              onResolveUnknown={resolveUnknown}
              artifactCards={artifactCards}
              chatArtifacts={chatArtifactCards}
              artifactProblems={artifactProblems}
              onOpenArtifact={openArtifactById}
              onOpenToolSettings={() => setView({ kind: "settings", route: { section: "tools" } })}
              onChangeLimit={() => setView({ kind: "settings", route: { section: "general" } })}
              onReportAnswer={(m) => void report("answer", m)}
              draft={draft}
              onDraft={setDraft}
              onOpenLink={openLink}
              aiNotice={showAiNotice}
              onDismissAiNotice={() => void dismissAiNotice()}
              skills={skills}
              skill={skill}
              answerSkills={answerSkills}
              onSkill={(n) => void chooseSkill(n)}
              onManageSkills={() => setView({ kind: "settings", route: { section: "skills" } })}
              attachments={attachments}
              incognito={activeConversation?.incognito === true}
            />
          </PictureLoader.Provider>
        ) : view.kind === "artifacts" ? (
          <ArtifactsPage
            api={api}
            projects={projects}
            onOpen={(r) => openArtifactIn(r.conversation_id, r.id)}
            onGoToChat={(r) => void open(r.conversation_id)}
            onNewChat={newChat}
            onChanged={(cid) => {
              // The open chat's cards and pane follow a rename, a delete or an Undo made here.
              if (openIdRef.current === cid) void refreshArtifacts(cid);
            }}
          />
        ) : view.kind === "projects" ? (
          <ProjectsPage
            projects={projects}
            state={projectsState}
            chats={conversations}
            pinned={pins.projects}
            onOpen={(id) => setView({ kind: "project", id })}
            onOpenSettings={(id) => setView({ kind: "project", id, settings: {} })}
            onNew={() => setView({ kind: "project", id: "new" })}
            onTogglePin={(p) => togglePin("project", p.id, !pins.projects.includes(p.id), p.name)}
            onDelete={(p) => void removeProject(p)}
            onRetry={() => void refreshProjects()}
          />
        ) : view.kind === "project" ? (
          view.id === "new" ? (
            <NewProjectView api={api} onCreated={(p) => void projectCreated(p, view.into)} />
          ) : openProject === undefined ? (
            <section className="settings" aria-label={t("shell-project-region")}>
              <div className="settings-column">
                {projectsState.kind === "error" ? (
                  <InlineMessage
                    tone="error"
                    action={
                      <Button size="sm" onClick={() => void refreshProjects()}>
                        {t("shell-retry")}
                      </Button>
                    }
                  >
                    {t("shell-project-load-failed", { reason: projectsState.message })}
                  </InlineMessage>
                ) : projectsState.kind === "loading" ? (
                  <p className="dn-help" role="status">
                    {t("shell-project-loading")}
                  </p>
                ) : (
                  <InlineMessage tone="info">{t("shell-project-gone")}</InlineMessage>
                )}
              </div>
            </section>
          ) : (
            view.settings !== undefined ? (
              <ProjectSettings
                api={api}
                project={openProject}
                draft={projectDrafts[openProject.id] ?? null}
                focus={view.settings.focus}
                onDraft={(d) =>
                  setProjectDrafts(({ [openProject.id]: _old, ...rest }) =>
                    d === null ? rest : { ...rest, [openProject.id]: d },
                  )
                }
                onSaved={projectSaved}
                onBack={() => setView({ kind: "project", id: openProject.id })}
                onDelete={() => void removeProject(openProject)}
                onFilesChanged={() => void refreshProjects()}
              />
            ) : (
              <ProjectHome
                api={api}
                project={openProject}
                chats={conversations.filter((c) => c.project_id === openProject.id)}
                pinnedChats={pins.chats}
                projectPinned={pins.projects.includes(openProject.id)}
                ready={ready}
                onConnect={() => goSettings({ section: "models", tab: "device" })}
                onStart={(text) => startInProject(openProject.id, text)}
                onOpenChat={(id) => void open(id)}
                onTogglePinProject={() =>
                  void togglePin("project", openProject.id, !pins.projects.includes(openProject.id), openProject.name)
                }
                onTogglePinChat={(c) => togglePin("chat", c.id, !pins.chats.includes(c.id), c.title)}
                onSettings={(focus) =>
                  setView({ kind: "project", id: openProject.id, settings: focus === undefined ? {} : { focus } })
                }
                onRename={renameChat}
                onRemoveFromProject={(c) => void moveChat(null, c.id)}
                onDeleteChat={(c) => void remove(c)}
              />
            )
          )
        ) : view.kind === "addon" ? (
          <div className="settings">
            <div className="settings-column">
              <AddonView
                key={`${view.addon}/${view.view}`}
                api={api}
                addon={view.addon}
                addonName={openAddonView?.addon_name ?? view.addon}
                view={view.view}
                title={openAddonView?.title ?? ""}
                changed={viewTicks[`${view.addon}/${view.view}`] ?? 0}
                describe={(ref) => describeModel(ref, catalog)}
                onSettings={goSettings}
                onOpenView={(addon, v) => setView({ kind: "addon", addon, view: v })}
                onOpenLink={openLink}
              />
            </div>
          </div>
        ) : (
          <SettingsView
            api={api}
            info={info}
            route={view.route}
            onRoute={(route) => setView({ kind: "settings", route })}
            onCatalog={setCatalog}
            servers={servers}
            addLink={addLink}
            onAddLinkClosed={closeAddLink}
            launchUpdate={launchUpdate}
            revealUpdates={revealUpdates}
            onContextSizeSaved={contextSizeSaved}
            onOpenMemorySource={(chat, message, quote) => {
              void open(chat);
              setFoundMessage({ chat, message, query: quote, from: "memory" });
            }}
            settingsViews={addonViews.filter((v) => v.placement === "settings")}
            renderAddonView={(v) => (
              <AddonView
                key={`${v.addon}/${v.view}`}
                api={api}
                addon={v.addon}
                addonName={v.addon_name}
                view={v.view}
                title={v.title}
                changed={viewTicks[`${v.addon}/${v.view}`] ?? 0}
                describe={(ref) => describeModel(ref, catalog)}
                onSettings={goSettings}
                onOpenView={(addon, view) => setView({ kind: "addon", addon, view })}
                onOpenLink={openLink}
              />
            )}
          />
        )}
      </main>
      <RecoveryKeyDialog api={api} open={recoveryOpen} onOpenChange={setRecoveryOpen} onMade={() => {}} />
      {showArtifacts && (
        <ArtifactPane
          api={api}
          artifacts={artifacts}
          openTabs={openTabs}
          onCloseTab={closeArtifactTab}
          detail={openArtifact === null ? null : (artifactDetails[openArtifact] ?? null)}
          frameUrl={frameUrl}
          onOpen={openArtifactById}
          focusRequest={focusRequest}
          onRestore={(aid, n) => void restoreArtifact(aid, n)}
          onFix={(prompt) => void send(prompt)}
          askRepair={askRepair}
          saveRepair={saveRepair}
          busy={chat.awaiting || chat.streamingId !== null}
          chatId={chat.conversationId}
          modelName={(ref) => modelName(ref, catalog)}
          modelLine={(ref) => {
            const info = describeModel(ref, catalog);
            return info === null ? null : { name: info.text, provider: providerName(ref, catalog) };
          }}
          mark={(type, v) => markArtifact(type, v.content, v.model, v.created_at)}
          onClose={toggleArtifacts}
          onStale={(aid) => void refreshArtifacts(openIdRef.current, aid)}
          notice={chatModelRef !== null && catalog?.models_without_tools.includes(chatModelRef) ? NO_ARTIFACT_TOOLS : null}
        />
      )}
      {consents[0] !== undefined && (
        <AddonConsent
          key={consents[0].id}
          api={api}
          request={consents[0]}
          onDone={() => setConsents((c) => c.slice(1))}
        />
      )}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
    </div>
    </TourProvider>
  );
}
