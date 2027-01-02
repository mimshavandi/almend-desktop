import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LangContext, dirOf } from "../i18n";
import type { Api } from "../ipc/commands";
import { tourText } from "../tour/text";
import type {
  AddModelLink,
  ApprovalPrompt,
  ArtifactDetail,
  ChatEvent,
  ChatExportResult,
  Conversation,
  ModelCatalog,
  Project,
  ChatFile,
  SentPicture,
  FileDrag,
  ProjectFile,
  Settings,
  StartNotice,
  ThinkingLevel,
  TourState,
  StoredMessage,
  ChatSummary,
  DefinitionView,
  LocalModelEvent,
  LocalModelRow,
  ToolEvent,
  UnknownOutcome,
  UpdateCheck,
  UpdateMode,
} from "../ipc/types";
import { App } from "./App";
import { frameKeyEvents } from "./ArtifactPane";
import { DATA_FILES_SENT, NODE_TEXT, NODE_TITLE, PROJECT_INSTRUCTIONS_SENT } from "./privacyText";
import { KEYCHAIN_SLOW_MS, KeychainNotice } from "./SettingsView";
import { ToastProvider } from "./toast";

/** The regular build: no add-ons, so no Add-ons page and no consent dialog. */
const noAddons = {
  addonsList: async () => [],
  nodeAddons: async () => {
    throw { code: "node_addons_unavailable", message: "unavailable" };
  },
  nodeAddonConsent: async () => null,
  nodeConnectServers: async () => {
    throw { code: "node_not_paired", message: "No Node." };
  },
  nodeConnectAdd: async () => ({ warning: null }),
  nodeConnectRemove: async () => ({ warning: null }),
  nodeConnectSignin: async () => null,
  nodeConnectCancelSignin: async () => null,
  nodeAddonsSetPaused: async (p: boolean) => p,
  addonsWatch: async () => null,
  addonDetail: async () => {
    throw { code: "invalid", message: "no add-ons" };
  },
  addonsPendingConsent: async () => [],
  addonConsent: async () => null,
  addonSetPermission: async () => null,
  addonSetToolAlwaysAsk: async () => null,
  addonSetEnabled: async () => null,
  addonCloudConsentBegin: async () => ({ token: "consent", chat_provider: "OpenAI", background_provider: "OpenAI" }),
  addonSetModelsLocalOnly: async () => null,
  addonsStartJobs: async () => null,
  addonsPaused: async () => false,
  addonsBudget: async () => ({ tokens: null, used_today: 0, suggested: null, reached_at: null }),
  addonsSetBudget: async () => null,
  addonsSetPaused: async () => null,
  addonSetJobEnabled: async () => null,
  addonSetMissedRule: async () => null,
  addonAnswerQuestion: async () => null,
  addonAnswerHeld: async () => null,
  addonViews: async () => [],
  addonViewRender: async () => {
    throw { code: "invalid", message: "no add-ons" };
  },
  addonViewPress: async () => {
    throw { code: "invalid", message: "no add-ons" };
  },
  addonViewsWatch: async () => null,
} satisfies Partial<Api>;

afterEach(() => {
  cleanup();
  localStorage.clear();
});

// The real renderer needs a webview (constructable stylesheets, sandboxed frames); record
// what the pane hands it instead. Its own behaviour is tested in ui/artifact-sandbox.
const shown = vi.hoisted(() => ({
  artifacts: [] as { id: string; versions: unknown[] }[],
  madeBy: [] as (string | null)[],
  opts: null as null | { allowNetwork?: (id: string) => boolean; onAllowNetwork?: (id: string) => void },
}));
vi.mock("@dn-artifacts", () => ({
  ArtifactView: class {
    constructor(
      private el: HTMLElement,
      private opts: { madeBy?: (v: { author: string; model?: string | null }) => string | null },
    ) {
      this.el.append(Object.assign(document.createElement("div"), { textContent: "sandbox view" }));
      shown.opts = this.opts as typeof shown.opts;
    }
    setArtifact(a: { id: string; versions: { author: string; model?: string | null }[] }) {
      shown.artifacts.push(a);
      const last = a.versions[a.versions.length - 1];
      shown.madeBy.push(last ? (this.opts.madeBy?.(last) ?? null) : null);
      return Promise.resolve();
    }
    focusContent() {}
    destroy() {}
  },
  versionLabel: (v: { n: number }) => `v${v.n}`,
}));

// Radix Select (the skill picker) calls these on open; jsdom lacks them.
Element.prototype.hasPointerCapture ??= () => false;
Element.prototype.releasePointerCapture ??= () => {};
Element.prototype.scrollIntoView ??= () => {};

/** Opens Settings on a section through the section list (#174). */
async function openSettings(section: "General" | "Models" | "Tools" | "Skills" | "About") {
  fireEvent.click(await screen.findByRole("button", { name: /^Settings/ }));
  const nav = await screen.findByRole("navigation", { name: "Settings sections" });
  fireEvent.click(within(nav).getByRole("button", { name: section }));
  await screen.findByRole("heading", { level: 1, name: section });
}

/** Moves to another section while Settings is open. */
function settingsSection(section: string) {
  const nav = screen.getByRole("navigation", { name: "Settings sections" });
  fireEvent.click(within(nav).getByRole("button", { name: section }));
}

/** Opens a sidebar chat's menu with the keyboard (Radix opens menus on Enter). */
async function chatMenu(title: string) {
  const trigger = await screen.findByRole("button", { name: `More actions for “${title}”` });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  await screen.findByRole("menu");
  return trigger;
}

/** Opens the composer's "+" menu (design ComposerPlus). */
async function openPlus() {
  const plus = await screen.findByRole("button", { name: "Add files and skills" });
  plus.focus();
  fireEvent.keyDown(plus, { key: "Enter" });
  await screen.findByRole("menu");
  return plus;
}

/** "+" → Attach files…, as the paperclip did before. */
async function attachFiles() {
  await openPlus();
  const item = await screen.findByRole("menuitem", { name: /^Attach files…/ });
  // Disabled while the last pick is still being added.
  await waitFor(() => expect(item.getAttribute("aria-disabled")).toBeNull());
  fireEvent.click(item);
}

/** "+" → Skill ▸ → the named choice. */
async function chooseSkill(name: string | RegExp) {
  await openPlus();
  const sub = await screen.findByRole("menuitem", { name: /^Skill/ });
  fireEvent.keyDown(sub, { key: "ArrowRight" });
  fireEvent.click(await screen.findByRole("menuitemradio", { name }));
}

async function chatMenuItem(title: string, item: string) {
  await chatMenu(title);
  fireEvent.click(await screen.findByRole("menuitem", { name: item }));
}

/** In-memory stand-in for the Rust commands. */
function fakeApi() {
  const launch = { result: null as UpdateCheck | null, mode: "off" as UpdateMode };
  const convs: Conversation[] = [];
  const discarded: string[] = [];
  const trash: Conversation[] = [];
  const projects: Project[] = [];
  const deletedProjects: Project[] = [];
  const files: ProjectFile[] = [];
  const removedFiles: ProjectFile[] = [];
  const created: (string | null)[] = [];
  /** Chat files (#370): what the next pick returns, and the soft-deleted ones. */
  const chat = {
    files: [] as (ChatFile & { removed: boolean })[],
    pick: [] as { name: string; size: number }[],
    skipped: [] as { name: string; reason: string }[],
    addCalls: [] as [string | null, string | null][],
    /** When set, the copy waits for it after the picked names are reported. */
    gate: null as Promise<void> | null,
    /** The chat pane's subscription to files dragged onto the window (#2053). */
    drag: null as ((d: FileDrag) => void) | null,
    dropTokens: [] as number[],
    released: [] as number[],
    /** The names of each paste (⌘V) sent to the engine. */
    pasted: [] as string[][],
    /** Sent pictures' thumbnails, by file id. */
    pictures: new Map<string, SentPicture>(),
  };
  const project = {
    failList: false,
    /** Pinning fails while set. */
    failPin: false,
    pick: [] as { name: string; size: number }[],
    skipped: [] as { name: string; reason: string }[],
    updates: [] as [string, string, string][],
    moves: [] as [string, string | null][],
    renames: [] as [string, string][],
    /** Pinned project and chat ids (#1141), most recent first. */
    pins: { projects: [] as string[], chats: [] as string[] },
  };
  let approvalSink: ((e: ToolEvent) => void) | null = null;
  const responses: [string, string][] = [];
  const resolved: [string, boolean][] = [];
  const unknowns: UnknownOutcome[] = [];
  let localSink: ((e: LocalModelEvent) => void) | null = null;
  const downloads: string[] = [];
  const pauses: string[] = [];
  const chatSkills = new Map<string, string | null>();
  const chatThinking = new Map<string, ThinkingLevel | null>();
  const modelCalls: [string, string][] = [];
  const answerSkills: { message_id: string; name: string; label: string }[] = [];
  const localRows: LocalModelRow[] = [
    {
      id: "m1",
      origin: "catalog",
      on_list: true,
      location: null,
      model_ref: "local:m1",
      name: "Tiny Model",
      repo: "org/tiny",
      quant: "Q4_K_M",
      size: 2_000_000_000,
      params_b: 1,
      capabilities: ["chat"],
      license: "cc-by-nc-4.0",
      license_warning: true,
      card_url: "https://huggingface.co/org/tiny",
      notes: "",
      state: { state: "not_downloaded" },
      fit: { status: "caution", estimated: true, reason: "Fits, with little memory left for other apps.", suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false },
      traits: null,
      remove_blocked: null,
    },
  ];
  const msgs = new Map<string, StoredMessage[]>();
  const summaries = new Map<string, ChatSummary>();
  const artifacts: ArtifactDetail[] = [];
  // As the backend leaves it: the only chat model filled the empty Chat slot (#219).
  let settings: Settings = { slots: { chat: "local:dev-fake" }, slots_filled: ["chat"], telemetry_enabled: false };
  let n = 0;
  const reports: [string, string | null][] = [];
  const links: string[] = [];
  let listener: ((ev: ChatEvent) => void) | null = null;
  const id = () => `id-${++n}`;
  const m = (cid: string, role: "user" | "assistant", text: string, status: StoredMessage["status"]): StoredMessage => ({
    id: id(),
    conversation_id: cid,
    role,
    content: text === "" ? [] : [{ type: "text", text }],
    tool_calls: [],
    tool_call_id: null,
    model: "local:dev-fake",
    status,
    finish_reason: null,
    error: null,
    created_at: n,
    updated_at: n,
  });
  const catalog = (): ModelCatalog => ({
    slots: [{ slot_id: "chat", label: "Chat", description: "Answers", capability: "chat" }],
    models: [
      { model_ref: "local:dev-fake", label: "Dev fake", source: "dev", capabilities: ["chat"], available: true, note: null, thinking_levels: [], thinking_always_on: false },
    ],
    providers: [{ id: "openai", name: "OpenAI", key: "none", models_error: null, models_listing: false }],
    remote_servers: [],
    local_models: localRows,
    key_store: "memory",
    keychain: { state: "ok" },
    settings,
    chat_model: null,
    models_without_tools: [],
    compute: null,
  });
  let tourState: TourState = { status: "new", done: [], hidden: false, collapsed: false };
  const api: Api = {
    voiceStatus: async () => ({
      settings: { dictation: null, model: null, language: null, close_on_blur: true, max_seconds: 60 },
      models: [],
      active_model: null,
      dictation_on: false,
      problem: null,
      languages: [],
      max_seconds_choices: [30, 60, 120, 300],
    }),
    voiceSetSettings: async () => {
      throw new Error("not in these tests");
    },
    voiceDownload: async () => null,
    voiceCancel: async () => null,
    voiceTranscribe: async () => ({ text: "" }),
    mcpSandboxActivity: async () => [],
    pickMcpFolder: async () => null,
    // The Windows artifact webview has no browser equivalent.
    artifactChildOpen: async () => {
      throw { code: "invalid", message: "the artifact webview is only used on Windows" };
    },
    artifactChildRender: async () => null,
    artifactChildBounds: async () => null,
    artifactChildFocus: async () => null,
    artifactChildClose: async () => null,
    messageSources: async () => null,
    searchMessages: async () => ({ messages: [], files: [], meanings: false }),
    knowledgeStatus: async () => ({ setup: false, model: null, embedding: null }),
    titlebarDoubleClick: async () => null,
    knowledgeDownload: async () => null,
    knowledgeSkipSetup: async () => null,
    blockCheck: async () => ({ component: null, problems: [] }),
    listBlockSends: async () => [],
    sendBlockAction: async () => { throw new Error("not used"); },
    appInfo: async () => ({ version: "0.1.0", dev_fake_model: true, data_dir: "/tmp", models_dir: "/tmp/models", updates: launch.mode }),
    diskEncryption: async () => ({ state: "encrypted", method: "file_vault" }),
    checkForUpdate: async () => ({ status: "up_to_date", current: "0.1.0" }) as const,
    installUpdate: async () => null,
    launchUpdateCheck: async () => launch.result,
    hubSearch: async () => ({ items: [], next: null }),
    hubRepo: async () => {
      throw { code: "model_unavailable", message: "not in this test" };
    },
    hubPull: async () => "local:x",
    hubCancel: async () => true,
    hubPullStatus: async () => ({}),
    watchAddLinks: async () => null,
    watchStart: async (on) => {
      on({ kind: "ready", notice: null, offer_recovery: false });
      return null;
    },
    restartApp: async () => null,
    dataProtection: async () => ({ state: "encrypted" }),
    recoverWithKey: async () => null,
    startEmpty: async () => null,
    recoveryKeyStatus: async () => ({ available: true, made_at: null, plain_copy: false }),
    recoveryKeyMake: async () => ({ key: "K7QM-2XD9-HTR4-WB6N-3FPA-Y8CE-V5ZJ-4GLU-H2SD-9XTQ-MN7R-KB3W-E6PA-C8YF", generation: 1 }),
    recoveryKeyConfirm: async () => ({ available: true, made_at: 1_766_200_000, plain_copy: false }),
    recoveryKeyDiscard: async () => null,
    recoveryKeySave: async () => true,
    recoveryKeyPrint: async () => null,
    addLinkDone: async () => null,
    hubResolveLink: async () => {
      throw { code: "model_unavailable", message: "not in this test" };
    },
    hfTokenStatus: async () => false,
    setHfToken: async () => true,
    deleteHfToken: async () => false,
    listMcpServers: async () => ({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } }),
    sandboxPermissionStatus: async () => ({ state: "not_needed" }),
    sandboxPermissionAllow: async () => ({ state: "allowed", since_ms: 0 }),
    sandboxPermissionRemove: async () => ({ state: "not_allowed" }),
    sandboxPermissionCancel: async () => null,
    saveMcpServer: async () => ({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } }),
    removeMcpServer: async () => ({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } }),
    connectCatalogue: async () => ({ entries: [] }),
    connectOwnApp: async () => {
      throw { code: "not_found", message: "not in the list" };
    },
    connectService: async () => ({ entries: [] }),
    restoreMcpServer: async () => ({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } }),
    reconnectMcpServer: async () => null,
    signInMcpServer: async () => null,
    signOutMcpServer: async () => ({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } }),
    listMcpTools: async (serverId) => ({ server_id: serverId, connected: false, tools: [] }),
    addonSetOriginGrant: async () => null,
    setCloudConsent: async () => ({ allowed: true, asked: true }),
    setMcpToolChoice: async (serverId) => ({ server_id: serverId, connected: false, tools: [] }),
    setMcpToolAlwaysAsk: async (serverId) => ({ server_id: serverId, connected: false, tools: [] }),
    markMcpToolsReviewed: async (serverId) => ({ server_id: serverId, connected: false, tools: [] }),
    openLink: async (url) => {
      links.push(url);
      return true;
    },
    openTrustedLink: async (url) => {
      links.push(url);
      return true;
    },
    reportProblem: async (kind, messageId) => {
      reports.push([kind, messageId ?? null]);
      return null;
    },
    performanceMachine: async () => ({ chip: "", cores_logical: 8, cores_physical: 8, memory_bytes: 16 * 2 ** 30, unified_memory: false, system: "", disk_free_bytes: null }),
    performanceSample: async () => ({ cpu_percent: null, memory_bytes: 2 ** 30, total_memory_bytes: 16 * 2 ** 30, battery: null, battery_unreadable: false }),
    performanceDisk: async () => ({ models_bytes: 0, data_bytes: 0, partial: false }),
    performanceStop: async () => null,
    performanceLoadedModels: async () => [],
    performanceGpus: async () => [],
    performanceUnload: async () => null,
    localDataSummary: async () => ({
      conversations: convs.length,
      artifacts: artifacts.length,
      data_dir: "/tmp",
      models_dir: "/tmp/models",
      models_bytes: 4_200_000_000,
      projects: projects.length,
      keychain: { entries: ["OpenAI key"], problem: null },
      encrypted: false,
    }),
    deleteAllLocalData: async () => {
      convs.length = 0;
      return null;
    },
    listConversations: async () => [...convs],
    createConversation: async (projectId = null, model = null, incognito = false) => {
      created.push(projectId);
      const c = { id: id(), title: "New chat", model, project_id: projectId, incognito, created_at: n, updated_at: n };
      if (model !== null) modelCalls.push([c.id, model]);
      convs.unshift(c);
      msgs.set(c.id, []);
      return c;
    },
    renameConversation: async (cid, title) => {
      project.renames.push([cid, title]);
      const c = convs.find((x) => x.id === cid);
      if (c) c.title = title;
      return null;
    },
    listProjects: async () => {
      if (project.failList) throw { code: "storage", message: "Could not read or write local data." };
      return projects.map((p) => ({
        ...p,
        chats: convs.filter((c) => c.project_id === p.id).length,
        files: files.filter((f) => f.project_id === p.id).length,
      }));
    },
    createProject: async (name) => {
      const p = { id: id(), name, instructions: "", created_at: n, updated_at: n };
      projects.push(p);
      return p;
    },
    updateProject: async (pid, name, instructions) => {
      project.updates.push([pid, name, instructions]);
      const p = projects.find((x) => x.id === pid);
      if (!p) throw { code: "not_found", message: "gone" };
      Object.assign(p, { name, instructions });
      return { ...p };
    },
    deleteProject: async (pid) => {
      const i = projects.findIndex((x) => x.id === pid);
      const [p] = projects.splice(i, 1);
      if (p) deletedProjects.push(p);
      const inside = convs.filter((c) => c.project_id === pid);
      for (const c of inside) {
        convs.splice(convs.indexOf(c), 1);
        trash.push(c);
      }
      return inside.length;
    },
    restoreProject: async (pid) => {
      const i = deletedProjects.findIndex((x) => x.id === pid);
      const [p] = deletedProjects.splice(i, 1);
      if (p) projects.push(p);
      for (const c of trash.filter((x) => x.project_id === pid)) {
        trash.splice(trash.indexOf(c), 1);
        convs.unshift(c);
      }
      return null;
    },
    moveConversation: async (cid, pid) => {
      project.moves.push([cid, pid]);
      const c = convs.find((x) => x.id === cid);
      if (!c) throw { code: "not_found", message: "conversation" };
      if (pid !== null && !projects.some((x) => x.id === pid)) throw { code: "not_found", message: "This project was deleted." };
      const before = c.project_id;
      c.project_id = pid;
      return before;
    },
    listProjectFiles: async (pid) => files.filter((f) => f.project_id === pid),
    listUnsearchableFiles: async () => [],
    listPins: async () => ({ projects: [...project.pins.projects], chats: [...project.pins.chats] }),
    setPinned: async (kind, pid, pinned) => {
      if (project.failPin) throw { code: "storage", message: "Could not read or write local data." };
      const list = kind === "project" ? project.pins.projects : project.pins.chats;
      const i = list.indexOf(pid);
      if (pinned && i < 0) list.unshift(pid);
      if (!pinned && i >= 0) list.splice(i, 1);
      return null;
    },
    listDefinitions: async () => ({ definitions: [], files: [] }),
    saveDefinition: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    setDefinitionStatus: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    deleteDefinition: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    restoreDefinition: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    getMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    setMemorySettings: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    listMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    listPendingMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    memoryWhy: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    addMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    editMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    keepMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    keepMemorySource: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    dismissMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    dismissAllMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    undoDismissMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    deleteMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    restoreMemory: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    deleteAllMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    restoreAllMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    exportMemories: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    listMemoryEntities: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    memoryEntity: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    listWaitingMap: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    addMemoryEntity: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    addMemoryAlias: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    removeMemoryAlias: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    removeMemoryLink: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    keepMemoryLink: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    dismissMemoryLink: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    keepEntitiesSeparate: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    dismissMemoryMerge: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    mergeMemoryEntities: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    undoMemoryMerge: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    deleteMemoryEntity: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    restoreMemoryEntity: async () => {
      throw { code: "invalid", message: "not in this test" };
    },
    addProjectFiles: async (pid) => {
      const added = project.pick.map((x) => ({
        id: id(),
        project_id: pid,
        name: x.name,
        media_type: "text/plain",
        size: x.size,
        sha256: "0".repeat(64),
        source_path: `/home/me/${x.name}`,
        created_at: n,
        updated_at: n,
      }));
      files.push(...added);
      return { cancelled: project.pick.length === 0 && project.skipped.length === 0, added, skipped: project.skipped };
    },
    removeProjectFile: async (_pid, fid) => {
      const i = files.findIndex((f) => f.id === fid);
      const [f] = files.splice(i, 1);
      if (f) removedFiles.push(f);
      return null;
    },
    restoreProjectFile: async (_pid, fid) => {
      const i = removedFiles.findIndex((f) => f.id === fid);
      const [f] = removedFiles.splice(i, 1);
      if (f) files.push(f);
      return null;
    },
    listChatFiles: async (cid) =>
      chat.files.filter((f) => f.conversation_id === cid && !f.removed).map(({ removed: _r, ...f }) => f),
    watchFileDrags: async (on) => {
      chat.drag = on;
      return null;
    },
    releaseDroppedFiles: async (token) => {
      chat.released.push(token);
      return null;
    },
    addPastedFiles: async (files, cid, projectId, model) => {
      chat.pasted.push(files.map((f) => f.name));
      return api.addChatFiles(cid, projectId, model, () => {});
    },
    chatPicture: async (_cid, fid) => chat.pictures.get(fid) ?? null,
    addDroppedFiles: async (token, cid, projectId, model, onProgress) => {
      chat.dropTokens.push(token);
      return api.addChatFiles(cid, projectId, model, onProgress);
    },
    addChatFiles: async (cid, projectId, model, onProgress) => {
      chat.addCalls.push([cid, projectId]);
      if (chat.pick.length === 0 && chat.skipped.length === 0) {
        return { cancelled: true, added: [], skipped: [], notes: [], conversation_id: null };
      }
      let conversationId = cid;
      if (conversationId === null) {
        const c = { id: id(), title: "New chat", model, project_id: projectId, incognito: false, created_at: n, updated_at: n };
        if (model !== null) modelCalls.push([c.id, model]);
        convs.unshift(c);
        msgs.set(c.id, []);
        conversationId = c.id;
      }
      for (const x of chat.pick) onProgress({ conversation_id: conversationId, name: x.name, state: "copying" });
      for (const x of chat.skipped) {
        onProgress({ conversation_id: conversationId, name: x.name, state: "copying" });
        onProgress({ conversation_id: conversationId, name: x.name, state: "skipped" });
      }
      if (chat.gate !== null) await chat.gate;
      for (const x of chat.pick) onProgress({ conversation_id: conversationId, name: x.name, state: "attached" });
      const added = chat.pick.map((x) => ({
        id: id(),
        conversation_id: conversationId,
        name: x.name,
        media_type: "text/csv",
        size: x.size,
        sha256: "0".repeat(64),
        created_at: n,
        missing: false,
        thumbnail: null,
      }));
      chat.files.push(...added.map((f) => ({ ...f, removed: false })));
      return { cancelled: false, added, skipped: chat.skipped, notes: [], conversation_id: conversationId };
    },
    removeChatFile: async (_cid, fid) => {
      const f = chat.files.find((x) => x.id === fid);
      if (f) f.removed = true;
      return null;
    },
    restoreChatFile: async (_cid, fid) => {
      const f = chat.files.find((x) => x.id === fid);
      if (f) f.removed = false;
      return null;
    },
    deleteConversation: async (cid) => {
      const i = convs.findIndex((c) => c.id === cid);
      const [c] = convs.splice(i, 1);
      if (c) trash.push(c);
      return null;
    },
    restoreConversation: async (cid) => {
      const i = trash.findIndex((c) => c.id === cid);
      const [c] = trash.splice(i, 1);
      if (c) convs.unshift(c);
      return null;
    },
    exportChat: async () => ({ status: "cancelled", place: null, made_safe: false, skipped: 0 }),
    discardIncognitoChat: async (cid) => {
      const i = convs.findIndex((c) => c.id === cid);
      if (i < 0) throw { code: "not_found", message: `conversation ${cid}` };
      if (!convs[i]!.incognito) throw { code: "invalid_input", message: "Only an incognito chat is deleted this way." };
      convs.splice(i, 1);
      discarded.push(cid);
      return null;
    },
    listMessages: async (cid) => [...(msgs.get(cid) ?? [])],
    getChatSummary: async (cid) => summaries.get(cid) ?? null,
    listSkills: async () => [
      { name: "proofread", label: "Proofread", description: "Fixes spelling and grammar.", allowed_tools: [], tools: [], source: "builtin" },
      { name: "explain-code", label: "Explain code", description: "Explains code.", allowed_tools: [], tools: [], source: "builtin" },
    ],
    getChatSkill: async (cid) => chatSkills.get(cid) ?? null,
    getChatThinking: async (cid) => chatThinking.get(cid) ?? null,
    setChatThinking: async (cid, level) => {
      chatThinking.set(cid, level);
      return null;
    },
    listAnswerSkills: async (cid) => answerSkills.filter((a) => msgs.get(cid)?.some((x) => x.id === a.message_id)),
    skillsOverview: async () => ({ skills: [], problems: [], folder: "/tmp/skills" }),
    reloadSkills: async () => ({ skills: [], problems: [], folder: "/tmp/skills" }),
    openSkillsFolder: async () => null,
    openLogFolder: async () => null,
    cancelSkillImport: async () => null,
    pickSkillFolder: async () => null,
    pickSkillZip: async () => null,
    importPickedSkill: async () => {
      throw new Error("not used");
    },
    setChatSkill: async (cid, skill) => {
      chatSkills.set(cid, skill);
      return null;
    },
    setChatModel: async (cid, model) => {
      modelCalls.push([cid, model]);
      const c = convs.find((x) => x.id === cid);
      if (c) c.model = model;
      return { grants_reset: false };
    },
    sendMessage: async (cid, text, onEvent) => {
      listener = onEvent;
      const u = m(cid, "user", text, "complete");
      // The pictures waiting in the composer go with the message and leave the row (#2053).
      for (const p of chat.files.filter((x) => x.conversation_id === cid && !x.removed && x.media_type.startsWith("image/"))) {
        u.content.push({ type: "image", attachment_id: p.id, mime_type: p.media_type });
        p.removed = true;
      }
      const a = m(cid, "assistant", "", "streaming");
      msgs.get(cid)?.push(u, a);
      const c = convs.find((x) => x.id === cid);
      if (c) c.title = text;
      const sk = chatSkills.get(cid);
      return { user_message: u, assistant_message: a, title: text, skill: sk === "proofread" ? "Proofread" : null, grants_reset: false };
    },
    sendRepairMessage: async () => {
      throw { code: "invalid_input", message: "No repair in this test." };
    },
    saveArtifactRepair: async () => {
      throw { code: "invalid_input", message: "No repair in this test." };
    },
    regenerate: async () => {
      throw { code: "invalid_input", message: "Nothing to regenerate." };
    },
    editMessage: async () => {
      throw { code: "invalid_input", message: "Only a message you sent, and that is shown, can be edited." };
    },
    chooseVersion: async () => {
      throw { code: "invalid_input", message: "message versions are off" };
    },
    chatVersions: async () => ({ on: true, max: 20, behind: [], forks: [] }),
    stopGeneration: async () => true,
    stopEverything: async () => ({
      idle: true,
      answers: 0,
      answers_left: 0,
      job_stopped: false,
      model_calls: 0,
      job_left: false,
      jobs_paused: false,
      jobs_were_paused: false,
      jobs_error: null,
      node: { state: "not_paired" },
    }),
    stopEverythingRunning: async () => ({ answers: 0, jobs: 0, model_calls: 0 }),
    stopEverythingWatch: async () => null,
    closeWindowWatch: async () => null,
    closeWindow: async () => null,
    getSettings: async () => settings,
    buildFeatures: async () => ({ paid: true }),
    getTour: async () => tourState,
    setTour: async (t) => {
      tourState = t;
      return t;
    },
    updateSettings: async (s) => {
      settings = s;
      return s;
    },
    listModels: async () => catalog(),
    checkKeys: async () => catalog(),
    nodeRole: async () => ({ role: "not_active" as const }),
    nodeRoleRetry: async () => ({ role: "not_active" as const }),
    nodeRoleDiscard: async () => ({ role: "not_active" as const }),
    nodeOverview: async () => ({ paired: null, this_computer: "MacBook Pro", online: false, status: null, devices: [], problem: null, sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 } }),
    nodeJoinBegin: async () => ({ numbers: ["0000", "0000", "0000"], address: "nas:7443" }),
    nodeJoinWait: async () => ({ paired: null, this_computer: "MacBook Pro", online: false, status: null, devices: [], problem: null, sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 } }),
    nodeJoinCancel: async () => null,
    nodeRemoveDevice: async () => ({ paired: null, this_computer: "MacBook Pro", online: false, status: null, devices: [], problem: null, sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 } }),
    nodeUnpair: async () => ({ paired: null, this_computer: "MacBook Pro", online: false, status: null, devices: [], problem: null, sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 } }),
    nodeSyncNow: async () => ({ paired: null, this_computer: "MacBook Pro", online: false, status: null, devices: [], problem: null, sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 } }),
    nodePairStart: async () => ({ link: "almend://pair?x", expires_at: 0, qr: ["1"] }),
    nodePairProgress: async () => ({ state: "none" as const }),
    nodePairAnswer: async () => ({ state: "declined" as const }),
    nodePairCancel: async () => null,
    planView: async () => ({ node: { role: "not_active" }, subscription: null, from_service: false, waiting_for_payment: false, reminders_shown: [] }),
    planSendCode: async () => null,
    planStartTrial: async () => { throw new Error("not in this test"); },
    planBuy: async () => { throw new Error("not in this test"); },
    planCheckPayment: async () => false,
    planCancelPayment: async () => false,
    planEnterLicence: async () => { throw new Error("not in this test"); },
    planRestore: async () => { throw new Error("not in this test"); },
    planRefresh: async () => { throw new Error("not in this test"); },
    planOpenSubscriptionPage: async () => { throw new Error("not in this test"); },
    planReminderShown: async () => null,
    nodeForget: async () => ({ paired: null, this_computer: "MacBook Pro", online: false, status: null, devices: [], problem: null, sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 } }),
    setProviderKey: async () => catalog(),
    addRemoteServer: async () => catalog(),
    refreshRemoteServer: async () => catalog(),
    removeRemoteServer: async () => catalog(),
    restoreRemoteServer: async () => catalog(),
    checkRemoteServer: async () => ({ state: "connected", models: 0 }) as const,
    modelContext: async () => ({ tokens: 200000, source: "published" }) as const,
    setNativeWebSearch: async () => null,
    setModelsOn: async () => null,
    modelUses: async () => ({}),
    setModelContextSize: async (_ref: string, tokens: number | null) =>
      ({ tokens, source: tokens === null ? null : "user" }) as const,
    setRemoteModelTools: async () => catalog(),
    serverAddress: async () => ({ place: "this_computer", named: false }),
    setRemoteServerForwards: async () => catalog(),
    updateRemoteServer: async () => catalog(),
    deleteProviderKey: async () => catalog(),
    restoreProviderKey: async () => catalog(),
    freePlanPresets: async () => [],
    addFreePlanServer: async () => catalog(),
    setGeminiRegion: async () => catalog(),
    checkProviderKey: async () => 0,
    refreshProviderModels: async () => catalog(),
    modelCheckResult: async () => null,
    modelCheckStart: async () => null,
    modelCheckStop: async () => null,
    modelCheckDelete: async () => null,
    denylistStatus: async () => ({ state: "active", issued: "2026-12-20", stale: false, message: null }),
    watchLocalModels: async (onEvent) => {
      localSink = onEvent;
      return localRows;
    },
    downloadModel: async (id) => {
      downloads.push(id);
      return null;
    },
    pauseDownload: async (id) => {
      pauses.push(id);
      return null;
    },
    removeLocalModel: async () => null,
    undoRemoveLocalModel: async () => null,
    localModelUse: async () => ({ loaded: false, tasks: [] }),
    stopUsingLocalModel: async () => "k",
    listHiddenLocalModels: async () => [],
    useLocalModelAgain: async () => null,
    previewCacheRemoval: async () => ({ token: "t", files: ["m.gguf"], folder: "/cache/models--o--n", freed: 1, shared_kept: 0 }),
    deleteCacheLocalModel: async () => ({ freed: 1, removed: 1 }),
    cancelDownload: async () => null,
    checkModelTools: async () => ({ kind: "chat", tool_support: "supported", source: "checked", label: "Chat · Tools" }),
    ...noAddons,
    watchTools: async (onEvent) => {
      approvalSink = onEvent;
      return { approvals: [], servers: [] };
    },
    respondApproval: async (requestId, decision) => {
      responses.push([requestId, decision]);
      return null;
    },
    // Like a real call, it answers after the page has rendered (a microtask would not).
    listArtifacts: async (cid) => {
      await new Promise((r) => setTimeout(r, 0));
      return artifacts
        .filter((a) => a.conversation_id === cid)
        .map((a) => ({ id: a.id, conversation_id: cid, artifact_type: a.artifact_type, title: a.title, latest_n: a.versions.length, created_at: "", updated_at: "" }));
    },
    listAllArtifacts: async () => {
      const items = artifacts.map((a) => {
        const chat = convs.find((c) => c.id === a.conversation_id);
        const project = projects.find((p) => p.id === chat?.project_id);
        return {
          id: a.id,
          conversation_id: a.conversation_id,
          chat_title: chat?.title ?? "Chat",
          project_id: project?.id ?? null,
          project_name: project?.name ?? null,
          artifact_type: a.artifact_type,
          title: a.title,
          latest_n: a.versions.length,
          file_count: 0,
          created_at: "2026-12-01T10:00:00Z",
          updated_at: "2026-12-02T10:00:00Z",
          excerpt: null,
        };
      });
      return { items, next_cursor: null, total: items.length, total_unfiltered: items.length };
    },
    renameArtifact: async (cid, aid, title) => {
      const a = artifacts.find((x) => x.id === aid);
      if (!a) throw { code: "not_found", message: "gone" };
      a.title = title;
      return { id: aid, conversation_id: cid, artifact_type: a.artifact_type, title, latest_n: a.versions.length, created_at: "", updated_at: "" };
    },
    deleteArtifact: async () => null,
    restoreArtifact: async () => null,
    downloadFile: async () => ({ status: "cancelled", services: [], made_safe: false }),
    exportArtifact: async () => ({ status: "cancelled", made_safe: false }),
    getArtifact: async (_cid, aid) => {
      const a = artifacts.find((x) => x.id === aid);
      if (!a) throw { code: "not_found", message: "gone" };
      return structuredClone(a);
    },
    artifactPermissions: async () => ({ grants: [], storage_used: 0, storage_max: 5 * 1024 * 1024, incognito: false, model: null, model_calls: 0, model_tokens: 0, model_max_calls: 50, model_max_tokens: 50_000 }),
    artifactSetGrant: async (_cid, _aid, capability, allowed) => ({ capability, allowed, paused: false, decided_at: "" }),
    artifactResolvePaused: async () => [],
    artifactSites: async () => [],
    artifactAddSite: async () => ({ host: "", added_at: "" }),
    artifactRemoveSite: async () => true,
    artifactBlockedSites: async () => [],
    artifactClearStorage: async () => 0,
    artifactRenderOpen: async () => ({ render: "r", token: "t" }),
    artifactRenderClose: async () => null,
    artifactBridgeCall: async () => ({ Err: { code: "not_allowed", message: "Storage isn't allowed for this artifact" } }),
    rollbackArtifact: async (_cid, aid, to) => {
      const a = artifacts.find((x) => x.id === aid);
      const src = a?.versions.find((v) => v.n === to);
      if (!a || !src) throw { code: "not_found", message: "gone" };
      a.versions.push({ ...src, n: a.versions.length + 1, parent_n: to, author: "user", model: null, message_id: null });
      return structuredClone(a);
    },
    listUnknownOutcomes: async () => [...unknowns],
    listActivity: async () => ({ entries: [], more: false, summary: { total: 0, by_result: [], by_tool: [] }, keep_full_text: false, unrecorded: 0, waiting: 0 }),
    exportActivity: async () => null,
    deleteActivity: async () => null,
    nodeActivityStatus: async () => ({
      paired: false,
      name: null,
      last_copied_ms: null,
      problem: null,
      delete_pending: false,
      failures: 0,
    }),
    retryNodeActivity: async () => ({
      paired: false,
      name: null,
      last_copied_ms: null,
      problem: null,
      delete_pending: false,
      failures: 0,
    }),
    setActivityFullText: async () => null,
    reopenUnknownOutcome: async () => null,
    resolveUnknownOutcome: async (key, happened) => {
      resolved.push([key, happened]);
      unknowns.splice(0);
      return null;
    },
  };
  return {
    api,
    modelCalls,
    launch,
    chat,
    project,
    projects,
    files,
    created,
    convs,
    discarded,
    emit: (ev: ChatEvent) => listener?.(ev),
    msgs,
    summaries,
    approve: (e: ToolEvent) => approvalSink?.(e),
    responses,
    resolved,
    unknowns,
    artifacts,
    local: (e: LocalModelEvent) => localSink?.(e),
    downloads,
    pauses,
    localRows,
    reports,
    links,
    chatSkills,
    chatThinking,
    answerSkills,
  };
}

describe("App", () => {
  it("shows a card for an artifact the answer made and opens it in the pane", async () => {
    const { api, emit, artifacts } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Make an HTML artifact" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    const conv = "id-1";
    const assistantId = "id-3";
    artifacts.push({
      id: "art-1",
      conversation_id: conv,
      artifact_type: { kind: "html" },
      title: "Fake artifact",
      versions: [
        { n: 1, content: "<h1>Version one</h1>", author: "model", parent_n: null, message_id: assistantId, created_at: "2026-11-24T10:00:00Z", model: "local:dev-fake" },
      ],
    });
    act(() => {
      emit({ type: "artifact_changed", message_id: assistantId, conversation_id: conv, artifact_id: "art-1", title: "Fake artifact", version: 1 });
      emit({ type: "text_delta", message_id: assistantId, offset: 0, text: "Made it." });
      emit({ type: "done", message_id: assistantId, finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 2, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    const card = await screen.findByTestId("artifact-card");
    expect(card.textContent).toContain("Fake artifact");
    expect(card.textContent).toContain("HTML · v1");
    // The pane opened on it and named the model that made it.
    await waitFor(() => expect(shown.artifacts.at(-1)?.id).toBe("art-1"));
    expect(shown.madeBy.at(-1)).toBe("Dev fake");
    fireEvent.click(screen.getByRole("button", { name: "Open Fake artifact" }));
    expect(screen.getByTestId("artifact-host").hidden).toBe(false);

    // Network allowed for v1 doesn't carry over to a new version the model writes.
    shown.opts?.onAllowNetwork?.("art-1");
    expect(shown.opts?.allowNetwork?.("art-1")).toBe(true);
    const art = artifacts[0];
    if (!art) throw new Error("no artifact");
    art.versions.push({ ...art.versions[0]!, n: 2, parent_n: 1, content: "<h1>Version two</h1>" });
    act(() => {
      emit({ type: "artifact_changed", message_id: assistantId, conversation_id: conv, artifact_id: "art-1", title: "Fake artifact", version: 2 });
    });
    await waitFor(() => expect(shown.artifacts.at(-1)?.versions.length).toBe(2));
    expect(shown.opts?.allowNetwork?.("art-1")).toBe(false);
  });

  // An answer whose create call worked, then the artifact as the store reports it.
  async function madeArtifact(version: Record<string, unknown>, getFails: boolean) {
    const { api, emit, artifacts } = fakeApi();
    if (getFails) api.getArtifact = async () => { throw { code: "corrupt", message: "Its stored text can't be read." }; };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Make an HTML artifact" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    const conv = "id-1";
    const assistantId = "id-3";
    artifacts.push({
      id: "art-1",
      conversation_id: conv,
      artifact_type: { kind: "html" },
      title: "Fake artifact",
      versions: [
        { n: 1, content: "<h1>One</h1>", author: "model", parent_n: null, message_id: assistantId, created_at: "2026-11-24T10:00:00Z", model: "local:dev-fake", ...version },
      ],
    } as never);
    act(() => {
      emit({ type: "tool_call_started", message_id: assistantId, call_id: "c1", name: "artifact_create", arguments: {} });
      emit({ type: "tool_call_finished", message_id: assistantId, call_id: "c1", is_error: false, summary: JSON.stringify({ ok: true, id: "art-1", title: "Fake artifact", version: 1 }), failure: null });
      emit({ type: "artifact_changed", message_id: assistantId, conversation_id: conv, artifact_id: "art-1", title: "Fake artifact", version: 1 });
    });
  }

  it("shows the card of a created artifact whose version names no message (saved by an older build or after a restart)", async () => {
    await madeArtifact({ message_id: null }, false);
    const card = await screen.findByTestId("artifact-card");
    expect(card.textContent).toContain("Fake artifact");
  });

  it("says so, next to the call, when the artifact cannot be loaded, instead of showing nothing", async () => {
    await madeArtifact({}, true);
    expect(await screen.findByText(/“Fake artifact” couldn't be loaded\. Its stored text can't be read\./)).toBeTruthy();
    expect(screen.queryByTestId("artifact-card")).toBeNull();
  });

  it("adds a tab for each artifact, keeps the others when one is opened again, and closes tabs with their ×", async () => {
    const { api, emit, artifacts } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Make two artifacts" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    const conv = "id-1";
    const assistantId = "id-3";
    const make = (id: string, title: string) =>
      artifacts.push({
        id,
        conversation_id: conv,
        artifact_type: { kind: "html" },
        title,
        versions: [{ n: 1, content: `<h1>${title}</h1>`, author: "model", parent_n: null, message_id: assistantId, created_at: "2026-11-24T10:00:00Z", model: "local:dev-fake" }],
      });
    const changed = (id: string, title: string) =>
      act(() => {
        emit({ type: "artifact_changed", message_id: assistantId, conversation_id: conv, artifact_id: id, title, version: 1 });
      });
    const tabTitles = () => screen.queryAllByTestId("artifact-tab").map((t) => t.textContent);
    make("art-1", "Snake Game");
    changed("art-1", "Snake Game");
    await waitFor(() => expect(tabTitles()).toEqual(["Snake Game"]));
    make("art-2", "Airport Dashboard");
    changed("art-2", "Airport Dashboard");
    await waitFor(() => expect(tabTitles()).toEqual(["Snake Game", "Airport Dashboard"]));
    const shownTab = () => screen.getAllByTestId("artifact-tab").find((t) => t.getAttribute("aria-current") === "true")?.textContent;
    expect(shownTab()).toBe("Airport Dashboard");

    // Closing the shown, last tab moves to the previous one.
    fireEvent.click(screen.getByRole("button", { name: "Close Airport Dashboard" }));
    expect(tabTitles()).toEqual(["Snake Game"]);
    expect(shownTab()).toBe("Snake Game");

    // Opening it again from its card adds the tab back and shows it; the other tab stays.
    fireEvent.click(screen.getByRole("button", { name: "Open Airport Dashboard" }));
    expect(tabTitles()).toEqual(["Snake Game", "Airport Dashboard"]);
    expect(shownTab()).toBe("Airport Dashboard");
    // Opening the one that is open only shows it.
    fireEvent.click(screen.getByRole("button", { name: "Open Snake Game" }));
    expect(tabTitles()).toEqual(["Snake Game", "Airport Dashboard"]);
    expect(shownTab()).toBe("Snake Game");

    // Closing the shown, first tab moves to the next one; closing the last one closes the pane.
    fireEvent.click(screen.getByRole("button", { name: "Close Snake Game" }));
    expect(tabTitles()).toEqual(["Airport Dashboard"]);
    expect(shownTab()).toBe("Airport Dashboard");
    fireEvent.click(screen.getByRole("button", { name: "Close Airport Dashboard" }));
    expect(screen.queryByTestId("artifact-pane")).toBeNull();

    // Showing the pane again: no tab is open, and the artifacts are in the menu.
    fireEvent.click(screen.getByRole("button", { name: "Show artifacts" }));
    expect(tabTitles()).toEqual([]);
    expect(screen.getByTestId("artifact-more").textContent).toContain("Open an artifact");
  });

  it("⌘W from the Mac menu closes the artifact tab that has the focus, and otherwise the window", async () => {
    const { api, emit, artifacts } = fakeApi();
    let menu: () => void = () => {};
    api.closeWindowWatch = async (f) => {
      menu = f;
      return null;
    };
    const closeWindow = vi.fn(async () => null);
    api.closeWindow = closeWindow;
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Make an HTML artifact" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    for (const [id, title] of [["art-1", "Snake Game"], ["art-2", "Airport Dashboard"]] as const) {
      artifacts.push({
        id,
        conversation_id: "id-1",
        artifact_type: { kind: "html" },
        title,
        versions: [{ n: 1, content: `<h1>${title}</h1>`, author: "model", parent_n: null, message_id: "id-3", created_at: "2026-11-24T10:00:00Z", model: "local:dev-fake" }],
      });
      act(() => {
        emit({ type: "artifact_changed", message_id: "id-3", conversation_id: "id-1", artifact_id: id, title, version: 1 });
      });
      await waitFor(() => expect(screen.getByRole("button", { name: `Close ${title}` })).toBeTruthy());
    }
    const titles = () => screen.queryAllByTestId("artifact-tab").map((t) => t.textContent);
    expect(titles()).toEqual(["Snake Game", "Airport Dashboard"]);

    // Focus in the message box: ⌘W closes the window and leaves the tabs.
    box.focus();
    await act(async () => menu());
    expect(closeWindow).toHaveBeenCalledTimes(1);
    expect(titles()).toEqual(["Snake Game", "Airport Dashboard"]);

    // Focus on a tab (or anything in the pane): it closes the shown tab, not the window.
    screen.getAllByTestId("artifact-tab")[0]!.focus();
    await act(async () => menu());
    expect(titles()).toEqual(["Snake Game"]);
    expect(closeWindow).toHaveBeenCalledTimes(1);

    // The last tab closes the pane; the next ⌘W, with the pane gone, closes the window.
    screen.getAllByTestId("artifact-tab")[0]!.focus();
    await act(async () => menu());
    expect(screen.queryByTestId("artifact-pane")).toBeNull();
    await act(async () => menu());
    expect(closeWindow).toHaveBeenCalledTimes(2);
  });

  it("starts with the artifact pane closed when the window is too narrow to show it beside the chat", async () => {
    const matchMedia = vi.fn((q: string) => ({ matches: q === "(max-width: 1023px)" }) as MediaQueryList);
    vi.stubGlobal("matchMedia", matchMedia);
    try {
      const { api } = fakeApi();
      render(<App api={api} />);
      expect(await screen.findByText("What can I help with?")).toBeTruthy();
      expect(screen.queryByTestId("artifact-pane")).toBeNull();
      fireEvent.click(screen.getByTestId("new-chat"));
      fireEvent.click(screen.getByRole("button", { name: "Show artifacts" }));
      expect(screen.getByTestId("artifact-pane")).toBeTruthy();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("says a model can't make artifacts only for the chat's own model", async () => {
    for (const [without, shown] of [
      [["local:dev-fake"], true],
      [["byok:anthropic:other"], false],
    ] as const) {
      const { api } = fakeApi();
      const base = await api.listModels();
      api.listModels = async () => ({ ...base, chat_model: "local:dev-fake", models_without_tools: [...without] });
      const { unmount } = render(<App api={api} />);
      expect(await screen.findByText("What can I help with?")).toBeTruthy();
      await waitFor(() => expect(screen.queryByTestId("artifacts-notice") !== null).toBe(shown));
      unmount();
    }
  });

  it("sends a message and renders the streamed answer as markdown", async () => {
    const { api, emit } = fakeApi();
    render(<App api={api} />);
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
    expect(screen.getByTestId("artifact-pane")).toBeTruthy();
    expect(screen.getByText("No chats yet")).toBeTruthy();

    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "Hello" } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    const assistantId = "id-3";
    act(() => {
      emit({ type: "text_delta", message_id: assistantId, offset: 0, text: "Hi **there**" });
    });
    expect((await screen.findByText("there")).tagName).toBe("STRONG");
    act(() => {
      emit({ type: "done", message_id: assistantId, finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 2, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    expect(await screen.findByRole("button", { name: "Retry" })).toBeTruthy();
    await waitFor(() => expect(screen.getByRole("button", { name: "Hello" })).toBeTruthy());
    // The model badge says where the answer ran.
    expect(screen.getAllByText(/On this device/).length).toBeGreaterThan(0);
  });

  it("reads a chat's versions again when the window comes back, as sync may have changed them", async () => {
    const { api, emit } = fakeApi();
    let reads = 0;
    api.chatVersions = async () => {
      reads += 1;
      return { on: reads === 1, max: 20, behind: [], forks: [] };
    };
    render(<App api={api} />);
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "one" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    act(() => {
      emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    await waitFor(() => expect(reads).toBeGreaterThan(0));
    const before = reads;
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(reads).toBe(before + 1));
  });

  it("after an edit, focus is on the new message's Edit; after a switch, on the arrow used, read out", async () => {
    const { api, emit, msgs } = fakeApi();
    const usage = { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 };
    render(<App api={api} />);
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "one" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    act(() => {
      emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage });
    });
    const [q1, a1] = msgs.get("id-1") ?? [];
    if (!q1 || !a1) throw new Error("no messages");
    // As the store keeps it once the answer is done.
    a1.status = "complete";
    const q2: StoredMessage = { ...q1, id: "q2", content: [{ type: "text", text: "two" }], versions: { index: 2, count: 2, previous: q1.id, next: null } };
    const a2: StoredMessage = { ...a1, id: "a2", status: "streaming" };
    const first = { ...q1, versions: { index: 1, count: 2, previous: null, next: "q2" } };
    let onEvent: ((ev: ChatEvent) => void) | null = null;
    api.editMessage = async (_c, _m, _t, listen) => {
      onEvent = listen;
      msgs.set("id-1", [q2, a2]);
      return { user_message: q2, assistant_message: a2, title: null, skill: null, grants_reset: false, edit: "version" };
    };
    api.chooseVersion = async () => {
      msgs.set("id-1", [first, { ...a1, status: "complete" }]);
      return null;
    };
    await waitFor(() => expect(screen.getByRole("button", { name: "Edit message" }).getAttribute("aria-disabled")).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Edit message" }), { target: { value: "two" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("Edit message"));
    act(() => {
      onEvent?.({ type: "done", message_id: "a2", finish_reason: "stop", usage });
    });
    a2.status = "complete";
    await waitFor(() => expect(screen.getByRole("button", { name: "Previous version" }).getAttribute("aria-disabled")).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Previous version" }));
    await waitFor(() => expect(screen.getByText("1 of 2")).toBeTruthy());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Previous version" }));
    await waitFor(() => expect(screen.getAllByRole("status").some((el) => el.textContent === "Version 1 of 2")).toBe(true));
  });

  it("marks where the earlier messages were summarised and shows the summary word for word", async () => {
    const { api, emit, msgs } = fakeApi();
    render(<App api={api} />);
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "Where was I?" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("button", { name: "Stop answer" })).toBeTruthy();
    const [userId, assistantId] = ["id-2", "id-3"];
    act(() => {
      emit({ type: "summarising", message_id: assistantId });
    });
    expect(await screen.findByText("Summarising earlier messages…")).toBeTruthy();
    act(() => {
      emit({
        type: "summarised",
        message_id: assistantId,
        first_verbatim: userId,
        summary: "The person's flight is LH 2024.",
      });
    });
    const marker = await screen.findByRole("separator", { name: "Earlier messages summarised for the model" });
    expect(marker).toBeTruthy();
    const show = screen.getByRole("button", { name: "Show summary" });
    expect(show.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("The person's flight is LH 2024.")).toBeNull();
    fireEvent.click(show);
    expect(show.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("The person's flight is LH 2024.")).toBeTruthy();
    // Every message stays on screen.
    expect(screen.getByTestId("message-user").querySelector(".bubble")?.textContent).toBe("Where was I?");

    // A chat still too long: the error offers a new chat; the message is kept.
    const failed =
      "This chat is too long for Dev fake, and summarising the earlier messages failed: the model stopped.";
    for (const list of msgs.values()) {
      for (const m of list) {
        if (m.id === assistantId) Object.assign(m, { status: "error", error: failed });
      }
    }
    act(() => {
      emit({
        type: "error",
        message_id: assistantId,
        message: failed,
        recovery: [{ action: "retry", after_seconds: null }, { action: "new_chat" }],
      });
    });
    expect(await screen.findByText(/summarising the earlier messages failed/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Start new chat" }));
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
  });

  it("picks a skill from the composer's + with the keyboard and keeps it with the new chat", async () => {
    const { api, chatSkills } = fakeApi();
    render(<App api={api} />);
    await openPlus();
    const sub = await screen.findByRole("menuitem", { name: /^Skill/ });
    expect(sub.textContent).toContain("No skill");
    fireEvent.keyDown(sub, { key: "ArrowRight" });
    const group = await screen.findByRole("group", { name: "Skill" });
    expect(group.getAttribute("aria-describedby")).not.toBeNull();
    expect(within(group).getByRole("menuitemradio", { name: "No skill" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(within(group).getByRole("menuitemradio", { name: /^Proofread/ }));
    const chip = await screen.findByTestId("skill-chip");
    expect(chip.textContent).toContain("Skill: Proofread");
    expect(screen.getByTestId("skill-status").textContent).toBe("Skill Proofread chosen");
    expect(document.getElementById("composer-skill-d")?.textContent).toContain("never skips a tool approval");

    // The chat doesn't exist yet: the first message creates it with the chosen skill.
    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "Check this" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(chatSkills.get("id-1")).toBe("proofread"));


    // Removing the chip saves no skill at once for an existing chat; focus goes to the +.
    fireEvent.click(within(chip).getByRole("button", { name: "Remove skill Proofread" }));
    await waitFor(() => expect(chatSkills.get("id-1")).toBeNull());
    expect(screen.queryByTestId("skill-chip")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add files and skills" }));
  });

  it("stops everything from the title bar, with Ctrl+Shift+., and the Mac menu's request", async () => {
    const { api } = fakeApi();
    let running = { answers: 1, jobs: 1, model_calls: 0 };
    api.stopEverythingRunning = async () => running;
    const stopEverything = vi.fn(async () => {
      running = { answers: 0, jobs: 0, model_calls: 0 };
      return {
        idle: false,
        answers: 1,
        answers_left: 0,
        job_stopped: true,
        model_calls: 0,
        job_left: false,
        jobs_paused: true,
        jobs_were_paused: false,
        jobs_error: null,
        node: { state: "not_paired" as const },
      };
    });
    api.stopEverything = stopEverything;
    let menu: () => void = () => {};
    api.stopEverythingWatch = async (f) => {
      menu = f;
      return null;
    };
    render(<App api={api} />);
    // Shown while something runs, in the title bar, with what it would stop.
    const button = await screen.findByRole("button", { name: "Stop everything" });
    expect(button.closest(".titlebar")).not.toBeNull();
    fireEvent.click(button);
    expect(await screen.findByText("Stopped 1 answer and a background job, and paused background jobs.")).toBeTruthy();
    expect(stopEverything).toHaveBeenCalledTimes(1);
    // Gone again once nothing runs.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Stop everything" })).toBeNull());
    // The keyboard and the Mac menu reach the same command, a moment apart.
    await new Promise((r) => setTimeout(r, 600));
    fireEvent.keyDown(window, { key: ">", code: "Period", ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(stopEverything).toHaveBeenCalledTimes(2));
    await new Promise((r) => setTimeout(r, 600));
    await act(async () => menu());
    await waitFor(() => expect(stopEverything).toHaveBeenCalledTimes(3));
    // On a Mac the menu and the key can both report one press: it runs once.
    await new Promise((r) => setTimeout(r, 600));
    fireEvent.keyDown(window, { key: ">", code: "Period", metaKey: true, shiftKey: true });
    await act(async () => menu());
    await waitFor(() => expect(stopEverything).toHaveBeenCalledTimes(4));
    await new Promise((r) => setTimeout(r, 100));
    expect(stopEverything).toHaveBeenCalledTimes(4);
  });

  it("discloses AI answers: first-run notice, composer line, labelled answers", async () => {
    const { api, emit } = fakeApi();
    let saved: Settings | null = null;
    const update = api.updateSettings;
    api.updateSettings = async (s) => {
      saved = s;
      return update(s);
    };
    render(<App api={api} />);
    expect(await screen.findByText(/Almend lets you chat with AI models you choose/)).toBeTruthy();
    // The persistent line is part of the composer's description for screen readers.
    const box = screen.getByLabelText("Message");
    expect(box.getAttribute("aria-describedby")).toContain("composer-disclosure");
    expect(document.getElementById("composer-disclosure")?.textContent).toContain("can be wrong");

    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(screen.queryByText(/Almend lets you chat with AI models you choose/)).toBeNull());
    expect(document.activeElement).toBe(box);
    expect(saved).toMatchObject({ ai_notice_seen: true });
    // The line by the composer stays.
    expect(document.getElementById("composer-disclosure")).toBeTruthy();

    fireEvent.change(box, { target: { value: "Hello" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    act(() => {
      emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hi" });
      emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    const answer = await screen.findByTestId("message-assistant");
    expect(answer.getAttribute("data-ai-generated")).toBe("true");
    expect(answer.getAttribute("data-generator")).toBe("local:dev-fake");
    expect(answer.getAttribute("aria-label")).toMatch(/^AI answer from /);
  });

  it("shows the reasoning the model has done before its answer starts, and drops the line when it does", async () => {
    const { api, emit } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Edit the report" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    expect(await screen.findByText("Thinking…")).toBeTruthy();
    act(() => {
      emit({ type: "reasoning_delta", message_id: "id-3", text: "x".repeat(1500) });
      emit({ type: "reasoning_delta", message_id: "id-3", text: "y".repeat(340) });
    });
    expect(await screen.findByText("Reasoned 1,840 characters so far")).toBeTruthy();
    act(() => emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Done." }));
    await waitFor(() => expect(screen.queryByTestId("run-progress")).toBeNull());
  });

  it("reports a problem or an answer without sending chat content", async () => {
    const { api, emit, reports, msgs } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "private question" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    // The backend stores the finished answer; the list reloads from it.
    const stored = [...msgs.values()].flat().find((x) => x.role === "assistant");
    if (stored) {
      stored.content = [{ type: "text", text: "an answer" }];
      stored.status = "complete";
    }
    act(() => {
      emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "an answer" });
      emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    // Wait until the chat has settled (the list reloads after the answer ends).
    await waitFor(() => expect(screen.getByRole("button", { name: "private question" })).toBeTruthy());
    fireEvent.click(await screen.findByRole("button", { name: "Report this answer" }));
    await waitFor(() => expect(reports).toEqual([["answer", "id-3"]]));
    expect(await screen.findByText("Opened the report form in your browser")).toBeTruthy();

    await openSettings("About");
    fireEvent.click(await screen.findByRole("button", { name: "Report a problem" }));
    await waitFor(() => expect(reports).toEqual([["answer", "id-3"], ["problem", null]]));
    // Only kinds and message ids went to the backend: no chat text.
    expect(JSON.stringify(reports)).not.toContain("private question");
  });

  it("an almend:// link opens the add-model confirmation and downloads nothing by itself", async () => {
    const { api } = fakeApi();
    const calls: string[] = [];
    api.watchAddLinks = async () => ({ repo: "org/Tiny-GGUF", file: null, quant: "Q8_0", revision: null });
    api.hubResolveLink = async (link) => {
      calls.push(`resolve ${link.repo} ${link.quant ?? ""}`);
      return {
        id: "org/Tiny-GGUF",
        sha: "c".repeat(40),
        gated: false,
        license: { id: "apache-2.0", name: null, link: null, warning: null },
        card_url: "https://huggingface.co/org/Tiny-GGUF",
        selected: "Tiny-Q8_0",
        fit_unknown: false,
        params_b: null,
        traits: null,
        variants: [
          { name: "Tiny-Q4_K_M", quant: "Q4_K_M", total_size: 1e9, parts: 1, verifiable: true, fit: null, downloaded: null, progress: null },
          { name: "Tiny-Q8_0", quant: "Q8_0", total_size: 2e9, parts: 1, verifiable: true, fit: null, downloaded: null, progress: null },
        ],
      };
    };
    api.hubPull = async () => {
      calls.push("pull");
      return "local:x";
    };
    api.addLinkDone = async () => {
      calls.push("done");
      return null;
    };
    render(<App api={api} />);
    expect(await screen.findByText(/A link asked to add this model/)).toBeTruthy();
    const variants = await screen.findAllByTestId("hub-variant");
    expect(variants[0]!.textContent).toContain("Chosen by the link");
    expect(variants[0]!.getAttribute("data-selected")).toBe("true");
    expect(calls).toEqual(["resolve org/Tiny-GGUF Q8_0"]);
    expect(calls).not.toContain("pull");

    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(calls).toContain("done"));
    expect(screen.queryByText(/A link asked to add this model/)).toBeNull();
    expect(calls).not.toContain("pull");
  });

  it("a link mid-chat keeps the composer draft", async () => {
    const { api } = fakeApi();
    let deliver: ((l: AddModelLink) => void) | null = null;
    api.watchAddLinks = async (on) => {
      deliver = on;
      return null;
    };
    api.hubResolveLink = async () => {
      throw { code: "model_unavailable", message: "offline in this test" };
    };
    render(<App api={api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "half-written question" } });
    await waitFor(() => expect(deliver).not.toBeNull());
    act(() => deliver?.({ repo: "org/Tiny-GGUF", file: null, quant: null, revision: null }));
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    fireEvent.click(screen.getAllByRole("button", { name: /New chat/ })[0]!);
    const back = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    expect(back.value).toBe("half-written question");
  });

  it("Help and legal is on the About page, not General", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("General");
    expect(screen.queryByRole("heading", { level: 2, name: "Help and legal" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Report a problem" })).toBeNull();
    settingsSection("About");
    expect(await screen.findByRole("heading", { level: 2, name: "Help and legal" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Report a problem" })).toBeTruthy();
  });

  it("About opens the privacy policy and accessibility statement through the link confirm", async () => {
    const { api, links } = fakeApi();
    let fail = false;
    api.openLink = async (url) => {
      links.push(url);
      if (fail) throw { code: "unavailable", message: "Couldn't open your browser." };
      return false; // the user cancelled the native confirm
    };
    render(<App api={api} />);
    await openSettings("About");
    fireEvent.click(await screen.findByRole("button", { name: "Privacy policy" }));
    fireEvent.click(await screen.findByRole("button", { name: "Accessibility" }));
    await waitFor(() => expect(links).toEqual(["https://almend.ai/privacy", "https://almend.ai/accessibility"]));
    expect(screen.queryByText(/Couldn't open the page/)).toBeNull();
    expect(screen.queryByRole("button", { name: /Impressum|Imprint|Legal notice/ })).toBeNull();
    fail = true;
    fireEvent.click(screen.getByRole("button", { name: "Privacy policy" }));
    expect(await screen.findByText("Couldn't open the page. Couldn't open your browser.")).toBeTruthy();
  });

  it("links in answers go to the backend to confirm and open, never navigate the app", async () => {
    const { api, emit, msgs, links } = fakeApi();
    let refuse = false;
    api.openLink = async (url) => {
      links.push(url);
      if (refuse) throw { code: "invalid_input", message: "Only web links (http and https) open from answers." };
      return true;
    };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Where?" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    const text =
      "See [the docs](https://example.com/docs) or [mail us](mailto:a@example.com), https://auto.example/x and [rel](/x).";
    const stored = [...msgs.values()].flat().find((x) => x.role === "assistant");
    if (stored) {
      stored.content = [{ type: "text", text }];
      stored.status = "complete";
    }
    act(() => {
      emit({ type: "text_delta", message_id: "id-3", offset: 0, text });
      emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Where?" })).toBeTruthy());
    const before = window.location.href;
    const docs = await screen.findByRole("link", { name: "the docs" });
    const notPrevented = fireEvent.click(docs);
    expect(notPrevented).toBe(false); // default navigation cancelled
    expect(links).toEqual(["https://example.com/docs"]);
    expect(window.location.href).toBe(before);

    // Ctrl/Cmd-click is a normal click: same confirmed path, no new window.
    expect(fireEvent.click(docs, { ctrlKey: true })).toBe(false);
    expect(fireEvent.click(docs, { metaKey: true })).toBe(false);
    expect(links).toEqual(["https://example.com/docs", "https://example.com/docs", "https://example.com/docs"]);
    // Middle-click and drag can't bypass the confirmation.
    expect(fireEvent(docs, new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }))).toBe(false);
    expect(docs.getAttribute("draggable")).toBe("false");
    expect(fireEvent.dragStart(docs)).toBe(false);
    expect(links.length).toBe(3);
    // A bare URL is autolinked and takes the same path.
    fireEvent.click(screen.getByRole("link", { name: "https://auto.example/x" }));
    expect(links[3]).toBe("https://auto.example/x");
    // A relative link loses its href when sanitised: not a link, clicking does nothing.
    expect(screen.queryByRole("link", { name: "rel" })).toBeNull();
    fireEvent.click(screen.getByText("rel"));
    expect(links.length).toBe(4);
    links.splice(0);

    // Only http(s) opens: the backend refuses anything else and the user is told why.
    refuse = true;
    fireEvent.click(screen.getByRole("link", { name: "mail us" }));
    expect(links[0]).toBe("mailto:a@example.com");
    expect(await screen.findByText("Only web links (http and https) open from answers.")).toBeTruthy();
  });

  it("does not show the first-run notice once seen", async () => {
    const { api } = fakeApi();
    await api.updateSettings({ slots: {}, telemetry_enabled: false, ai_notice_seen: true });
    render(<App api={api} />);
    expect(await screen.findByText("What can I help with?")).toBeTruthy();
    expect(screen.queryByText(/Almend lets you chat with AI models you choose/)).toBeNull();
    expect(document.getElementById("composer-disclosure")).toBeTruthy();
  });

  it("says so when a turn with another model reset the chat's allowed tools", async () => {
    const { api } = fakeApi();
    const send = api.sendMessage;
    api.sendMessage = async (...args) => ({ ...(await send(...args)), grants_reset: true });
    render(<App api={api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByText("Allowed tools were reset because the model changed")).toBeTruthy();
  });

  describe("the thinking level of a chat (#1548)", () => {
    /** The fixture's catalog: the dev model has levels, another local model has none. */
    function withLevels(api: Api) {
      const list = api.listModels;
      api.listModels = async () => {
        const c = await list();
        return {
          ...c,
          models: [
            ...c.models.map((m) => (m.model_ref === "local:dev-fake" ? { ...m, thinking_levels: ["off", "low", "high"] as ThinkingLevel[] } : m)),
            { model_ref: "local:other", label: "Other", source: "dev" as const, capabilities: ["chat" as const], available: true, note: null, thinking_levels: [], thinking_always_on: false },
            { model_ref: "local:deep", label: "Deep", source: "dev" as const, capabilities: ["chat" as const], available: true, note: null, thinking_levels: ["medium", "high"] as ThinkingLevel[], thinking_always_on: false },
          ],
        };
      };
    }
    async function withDefault(api: Api, level: ThinkingLevel) {
      await api.updateSettings({ slots: { chat: "local:dev-fake" }, slots_filled: ["chat"], telemetry_enabled: false, default_thinking: level });
    }
    async function openThinking() {
      const trigger = await screen.findByRole("button", { name: /^Thinking level, / });
      trigger.focus();
      fireEvent.keyDown(trigger, { key: "Enter" });
      return screen.findByRole("menu");
    }

    it("has no control for a model without levels", async () => {
      const { api } = fakeApi();
      render(<App api={api} />);
      await screen.findByRole("button", { name: /^Model for this chat:/ });
      expect(screen.queryByRole("button", { name: /^Thinking level, / })).toBeNull();
    });

    it("lists Auto and only the model's levels, and saves the pick for the open chat", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const menu = await openThinking();
      expect(within(menu).getAllByRole("menuitemradio").map((i) => i.textContent?.split(/(?=[A-Z][a-z]+ )/)[0])).toEqual(["Auto", "Off", "Low", "High"]);
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Low/ }));
      await waitFor(() => expect(chatThinking.get(conv.id)).toBe("low"));
      expect(await screen.findByRole("button", { name: "Thinking level, Low" })).toBeTruthy();
    });

    it("shows the level a chat was saved with", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      chatThinking.set(conv.id, "high");
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      expect(await screen.findByRole("button", { name: "Thinking level, High" })).toBeTruthy();
    });

    it("drops a level the next model doesn't have, and says so", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      chatThinking.set(conv.id, "low");
      // The engine drops the level in the same step as the switch and says so in the result.
      api.setChatModel = async (cid) => {
        chatThinking.set(cid, null);
        return { grants_reset: false, thinking_dropped: "low" };
      };
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      await screen.findByRole("button", { name: "Thinking level, Low" });
      const picker = await screen.findByRole("button", { name: /^Model for this chat:/ });
      picker.focus();
      fireEvent.keyDown(picker, { key: "Enter" });
      fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitemradio", { name: /Deep/ }));
      expect(await screen.findByText(/Low thinking isn't available for .*Deep.*Using Auto\./)).toBeTruthy();
      expect(chatThinking.get(conv.id)).toBeNull();
      expect(await screen.findByRole("button", { name: "Thinking level, Auto" })).toBeTruthy();
    });

    it("a model that always thinks says why it has no Off", async () => {
      const { api } = fakeApi();
      const list = api.listModels;
      api.listModels = async () => {
        const c = await list();
        return {
          ...c,
          models: c.models.map((m) => ({ ...m, label: "Anthropic · Claude Opus", thinking_levels: ["low", "high"] as ThinkingLevel[], thinking_always_on: true })),
        };
      };
      render(<App api={api} />);
      const menu = await openThinking();
      expect(within(menu).getByText("Claude Opus always thinks, so there is no Off.")).toBeTruthy();
      expect(within(menu).queryByRole("menuitemradio", { name: /^Off/ })).toBeNull();
    });

    it("keeps a level the next model also has", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      chatThinking.set(conv.id, "high");
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      await screen.findByRole("button", { name: "Thinking level, High" });
      const picker = await screen.findByRole("button", { name: /^Model for this chat:/ });
      picker.focus();
      fireEvent.keyDown(picker, { key: "Enter" });
      fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitemradio", { name: /Deep/ }));
      expect(await screen.findByRole("button", { name: "Thinking level, High" })).toBeTruthy();
      expect(chatThinking.get(conv.id)).toBe("high");
    });

    it("a new chat starts from the default, and its own pick is saved when it is made", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      await withDefault(api, "low");
      render(<App api={api} />);
      expect(await screen.findByRole("button", { name: "Thinking level, Low" })).toBeTruthy();
      const menu = await openThinking();
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^High/ }));
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(chatThinking.get("id-1")).toBe("high"));
    });

    it("a new chat with the default and no pick of its own gets the default", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      await withDefault(api, "off");
      render(<App api={api} />);
      await screen.findByRole("button", { name: "Thinking level, Off" });
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(chatThinking.get("id-1")).toBe("off"));
    });

    it("Auto picked for a new chat beats the default, on screen and when the chat is made", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      await withDefault(api, "high");
      render(<App api={api} />);
      await screen.findByRole("button", { name: "Thinking level, High" });
      const menu = await openThinking();
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Auto/ }));
      expect(await screen.findByRole("button", { name: "Thinking level, Auto" })).toBeTruthy();
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await screen.findByTestId("run-progress");
      expect(chatThinking.has("id-1")).toBe(false);
    });

    it("the button still shows the default after the chat is made with it", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      await withDefault(api, "high");
      render(<App api={api} />);
      await screen.findByRole("button", { name: "Thinking level, High" });
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(chatThinking.get("id-1")).toBe("high"));
      expect(await screen.findByRole("button", { name: "Thinking level, High" })).toBeTruthy();
    });

    it("a switch that fails leaves the level as it was", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      chatThinking.set(conv.id, "low");
      api.setChatModel = async () => {
        throw { code: "model_unavailable", message: "Nope.", recovery: [] };
      };
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      await screen.findByRole("button", { name: "Thinking level, Low" });
      const picker = await screen.findByRole("button", { name: /^Model for this chat:/ });
      picker.focus();
      fireEvent.keyDown(picker, { key: "Enter" });
      fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitemradio", { name: /Deep/ }));
      expect(await screen.findByText("Nope.")).toBeTruthy();
      expect(chatThinking.get(conv.id)).toBe("low");
      expect(screen.queryByText(/isn't available for/)).toBeNull();
      expect(screen.getByRole("button", { name: "Thinking level, Low" })).toBeTruthy();
    });

    it("a turn that dropped the level because the model lacks it says so and goes to Auto", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      chatThinking.set(conv.id, "high");
      const send = api.sendMessage;
      api.sendMessage = async (...args) => ({ ...(await send(...args)), thinking_dropped: "high" as ThinkingLevel });
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      await screen.findByRole("button", { name: "Thinking level, High" });
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      expect(await screen.findByText(/High thinking isn't available for .*Using Auto\./)).toBeTruthy();
      expect(await screen.findByRole("button", { name: "Thinking level, Auto" })).toBeTruthy();
    });

    it("an older failed save doesn't undo a newer pick", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      let failFirst: (e: unknown) => void = () => {};
      let calls = 0;
      api.setChatThinking = async (cid, level) => {
        calls += 1;
        if (calls === 1) {
          await new Promise((_, reject) => {
            failFirst = reject;
          });
        }
        chatThinking.set(cid, level);
        return null;
      };
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      let menu = await openThinking();
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Low/ }));
      menu = await openThinking();
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^High/ }));
      await waitFor(() => expect(chatThinking.get(conv.id)).toBe("high"));
      failFirst({ code: "storage", message: "Disk full.", recovery: [] });
      expect(await screen.findByText(/Couldn't save the thinking level/)).toBeTruthy();
      // The newer pick stays on the button and in the chat.
      expect(screen.getByRole("button", { name: "Thinking level, High" })).toBeTruthy();
      expect(chatThinking.get(conv.id)).toBe("high");
    });

    it("a saved level that can't be read says so and offers Reset to Auto", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      const unreadable = {
        code: "thinking_unreadable",
        message: "The thinking level saved for this chat isn't one this version of Almend knows. Reset it to Auto.",
        recovery: [],
      };
      let broken = true;
      api.getChatThinking = async () => {
        if (broken) throw unreadable;
        return null;
      };
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      expect(await screen.findByText(/Reset it to Auto\./)).toBeTruthy();
      broken = false;
      fireEvent.click(screen.getByRole("button", { name: "Reset to Auto" }));
      await waitFor(() => expect(chatThinking.get(conv.id)).toBeNull());
      await waitFor(() => expect(screen.queryByText(/Reset it to Auto\./)).toBeNull());
      expect(screen.queryByRole("button", { name: "Reset to Auto" })).toBeNull();
    });

    it("a send that is refused for an unreadable level offers the same reset", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      api.sendMessage = async () => {
        throw { code: "thinking_unreadable", message: "The thinking level saved for this chat isn't one this version of Almend knows. Reset it to Auto.", recovery: [] };
      };
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      fireEvent.click(await screen.findByRole("button", { name: "Reset to Auto" }));
      await waitFor(() => expect(chatThinking.get(conv.id)).toBeNull());
    });

    it("a model that only thinks or doesn't says Off and On", async () => {
      const { api } = fakeApi();
      const list = api.listModels;
      api.listModels = async () => {
        const c = await list();
        return { ...c, models: c.models.map((m) => ({ ...m, thinking_levels: ["off", "high"] as ThinkingLevel[] })) };
      };
      render(<App api={api} />);
      const menu = await openThinking();
      expect(within(menu).getAllByRole("menuitemradio").map((i) => i.textContent?.replace(/(Auto|Off|On).*/, "$1"))).toEqual(["Auto", "Off", "On"]);
      expect(within(menu).queryByText("High")).toBeNull();
    });

    it("a default the model doesn't have is not used and not shown", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      await withDefault(api, "medium");
      const sent: string[] = [];
      const send = api.sendMessage;
      api.sendMessage = async (id, ...rest) => {
        sent.push(id);
        return send(id, ...rest);
      };
      render(<App api={api} />);
      await screen.findByRole("button", { name: "Thinking level, Auto" });
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(sent).toEqual(["id-1"]));
      expect(chatThinking.size).toBe(0);
    });
  });

  describe("a model per chat (#878)", () => {
    /** The fixture's catalog with another local model and a provider model without a key. */
    function withModels(api: Api, keyed = false) {
      const list = api.listModels;
      api.listModels = async () => {
        const c = await list();
        return {
          ...c,
          models: [
            ...c.models,
            { model_ref: "local:other", label: "Other", source: "dev", capabilities: ["chat"], available: true, note: null, thinking_levels: [], thinking_always_on: false },
            { model_ref: "byok:openai:gpt-5", label: "gpt-5", source: "byok", capabilities: ["chat"], available: keyed, note: null, thinking_levels: [], thinking_always_on: false },
          ],
        };
      };
    }

    async function openPicker() {
      const trigger = await screen.findByRole("button", { name: /^Model for this chat:/ });
      trigger.focus();
      fireEvent.keyDown(trigger, { key: "Enter" });
      return screen.findByRole("menu");
    }

    /** Types into the picker's search: the models come up in one flat list. */
    function searchPicker(_menu: HTMLElement, text: string) {
      fireEvent.change(screen.getByRole("combobox", { name: "Search models" }), { target: { value: text } });
    }

    it("picks a new chat's model before its first message and keeps the Chat slot", async () => {
      const { api, modelCalls } = fakeApi();
      withModels(api);
      render(<App api={api} />);
      const menu = await openPicker();
      searchPicker(menu, "Other");
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Other,/ }));
      expect(await screen.findByRole("button", { name: /^Model for this chat: On this device · Other/ })).toBeTruthy();
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(modelCalls).toEqual([["id-1", "local:other"]]));
    });

    it("switches an open chat, says so in the chat, and offers Set up for a model without a key", async () => {
      const { api, modelCalls } = fakeApi();
      withModels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      modelCalls.length = 0;
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      let menu = await openPicker();
      searchPicker(menu, "gpt-5");
      expect(within(menu).getByRole("menuitem", { name: /^gpt-5, .*not set up/ })).toBeTruthy();
      searchPicker(menu, "");
      searchPicker(menu, "Other");
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Other,/ }));
      await waitFor(() => expect(modelCalls).toEqual([[conv.id, "local:other"]]));
      expect(await screen.findByRole("button", { name: /^Model for this chat: On this device · Other/ })).toBeTruthy();
      menu = await openPicker();
      searchPicker(menu, "gpt-5");
      fireEvent.click(within(menu).getByRole("menuitem", { name: /^gpt-5,/ }));
      expect(await screen.findByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
      expect(modelCalls).toHaveLength(1);
    });

    it("a chat whose model is gone offers Choose another model, which opens the picker", async () => {
      const { api } = fakeApi();
      withModels(api);
      api.sendMessage = async () => {
        throw { code: "model_unavailable", message: "This chat's model isn't available. Choose another model.", recovery: [] };
      };
      render(<App api={api} />);
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      fireEvent.click(await screen.findByRole("button", { name: "Choose another model" }));
      expect(await screen.findByRole("menu")).toBeTruthy();
    });

    it("a picked model that can't answer creates no chat and sends nothing (#944)", async () => {
      const { api, modelCalls } = fakeApi();
      withModels(api);
      const create = api.createConversation;
      api.createConversation = async (projectId = null, model = null) => {
        if (model !== null) throw { code: "model_unavailable", message: "Other isn't available.", recovery: [] };
        return create(projectId, model);
      };
      let sent = 0;
      api.sendMessage = async () => {
        sent += 1;
        throw new Error("not reached");
      };
      render(<App api={api} />);
      const menu = await openPicker();
      searchPicker(menu, "Other");
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Other,/ }));
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      expect(await screen.findByText(/Other isn't available/)).toBeTruthy();
      expect(await api.listConversations()).toEqual([]);
      expect(sent).toBe(0);
      expect(modelCalls).toEqual([]);
    });

    it("a model picked before attaching a file is the new chat's, and its provider is named", async () => {
      const { api, modelCalls, chat } = fakeApi();
      withModels(api, true);
      render(<App api={api} />);
      const menu = await openPicker();
      searchPicker(menu, "gpt-5");
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^gpt-5,/ }));
      chat.pick = [{ name: "orders.csv", size: 676 }];
      await attachFiles();
      expect(await screen.findByText("orders.csv")).toBeTruthy();
      await waitFor(() => expect(modelCalls).toEqual([["id-1", "byok:openai:gpt-5"]]));
      // Said once as a notice the first time, and always behind the ⓘ at the end of the row.
      await waitFor(() =>
        expect(document.querySelector(".dn-toast-info")?.textContent).toMatch(/OpenAI gets what the data tools compute/),
      );
      expect(document.getElementById("chat-files-help")?.textContent).toMatch(/OpenAI gets what the data tools compute/);
      // Once per chat: the next attach doesn't say it again.
      fireEvent.click(within(document.querySelector(".dn-toast-info") as HTMLElement).getByRole("button", { name: "Dismiss" }));
      await waitFor(() => expect(document.querySelector(".dn-toast-info")).toBeNull());
      chat.pick = [{ name: "budget.xlsx", size: 2_458 }];
      await attachFiles();
      expect(await screen.findByText("budget.xlsx")).toBeTruthy();
      expect(document.querySelector(".dn-toast-info")).toBeNull();
    });

    it("consent finishes the switch in the chat it was asked for", async () => {
      const { api, modelCalls } = fakeApi();
      withModels(api, true);
      const a = await api.createConversation(null);
      const b = await api.createConversation(null);
      await api.renameConversation(a.id, "Chat A");
      await api.renameConversation(b.id, "Chat B");
      let refused = false;
      const set = api.setChatModel;
      api.setChatModel = async (cid, model) => {
        if (!refused) {
          refused = true;
          throw { code: "consent_needed", message: "This chat has content from Gmail.", consent: { server_id: "gmail", name: "Gmail" } };
        }
        return set(cid, model);
      };
      api.setCloudConsent = async (_id, allowed) => ({ allowed, asked: true });
      modelCalls.length = 0;
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: "Chat A" }));
      const menu = await openPicker();
      searchPicker(menu, "gpt-5");
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^gpt-5,/ }));
      expect(await screen.findByText("Can Gmail's content go to your cloud chat model?")).toBeTruthy();
      // Another chat opens while the question is up.
      const other = screen.getByRole("button", { name: "Chat B", hidden: true });
      fireEvent.click(other);
      await waitFor(() => expect(other.getAttribute("aria-current")).toBe("page"));
      fireEvent.click(screen.getByRole("button", { name: "Allow cloud models" }));
      await waitFor(() => expect(modelCalls).toEqual([[a.id, "byok:openai:gpt-5"]]));
    });

    it("can't switch while a reply streams", async () => {
      const { api } = fakeApi();
      withModels(api);
      render(<App api={api} />);
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() =>
        expect((screen.getByRole("button", { name: /^Model for this chat:/ }) as HTMLButtonElement).disabled).toBe(true),
      );
      expect(screen.getByRole("button", { name: /Wait for the reply to finish, or stop it/ })).toBeTruthy();
    });

    it("can't switch the model while a send is starting either", async () => {
      const { api } = fakeApi();
      withModels(api);
      api.sendMessage = () => new Promise(() => {});
      render(<App api={api} />);
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() =>
        expect((screen.getByRole("button", { name: /^Model for this chat:/ }) as HTMLButtonElement).disabled).toBe(true),
      );
    });
  });

  const doneUsage = { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 };

  it("shows the turn at once and says Loading <model>, then Thinking; the message box's stop works at each stage", async () => {
    const { api, emit } = fakeApi();
    let stops = 0;
    api.stopGeneration = async () => {
      stops += 1;
      return true;
    };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByTestId("run-progress")).toBeTruthy();
    expect(screen.getByText("Thinking…")).toBeTruthy();
    // Stop is the message box's button, from the moment the turn is shown; the row has none.
    expect(screen.getByTestId("stop-button")).toBeTruthy();
    expect(screen.queryByTestId("run-stop")).toBeNull();
    act(() => emit({ type: "model_loading", message_id: "id-3", model: "local:m1" }));
    expect(await screen.findByText(/^Loading .+…$/)).toBeTruthy();
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("loading");
    expect(screen.getByText(/seconds? so far/)).toBeTruthy();
    expect(screen.getByTestId("stop-button")).toBeTruthy();
    expect(screen.queryByTestId("run-stop")).toBeNull();
    act(() => emit({ type: "model_loaded", message_id: "id-3" }));
    expect(await screen.findByText("Thinking…")).toBeTruthy();
    expect(screen.queryByText(/^Loading /)).toBeNull();
    expect(screen.queryByTestId("run-stop")).toBeNull();
    fireEvent.click(screen.getByTestId("stop-button"));
    await waitFor(() => expect(stops).toBe(1));
  });

  it("an answer that has started and then goes quiet says what is happening, and a call being written is named (#1541)", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { api, emit, msgs } = fakeApi();
      const stopped: string[] = [];
      api.stopGeneration = async (cid) => {
        stopped.push(cid);
        return true;
      };
      render(<App api={api} />);
      const box = await screen.findByLabelText("Message");
      fireEvent.change(box, { target: { value: "add a count down for the start" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await screen.findByTestId("run-progress");
      // The model says one line, then writes a long tool call the stream doesn't show.
      act(() => emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Here's the implementation:" }));
      await waitFor(() => expect(screen.queryByTestId("run-progress")).toBeNull());
      expect(screen.queryByTestId("stream-note")).toBeNull();
      // Nothing arrives: after a few seconds the answer says so.
      await act(() => vi.advanceTimersByTimeAsync(3500));
      expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("quiet");
      expect(screen.getByTestId("stream-note").textContent).toContain("Waiting for the model…");
      // A call that is being written is named with its size, at once.
      act(() => emit({ type: "tool_call_progress", message_id: "id-3", name: "artifact_update", bytes: 5120 }));
      expect(screen.getByTestId("stream-note").textContent).toContain("Editing the artifact…");
      expect(screen.getByTestId("stream-note").textContent).toContain("5.0 KB so far");
      // The line has no Stop of its own; the message box's stop ends the answer.
      expect(screen.queryByTestId("run-stop")).toBeNull();
      fireEvent.click(screen.getByTestId("stop-button"));
      await waitFor(() => expect(stopped).toEqual([[...msgs.keys()][0]]));
      // When the call is complete the note goes and stays away while the tool runs, longer than
      // the quiet time (the tool card says it is running).
      act(() => emit({ type: "tool_call_started", message_id: "id-3", call_id: "c1", name: "artifact_update", arguments: {} }));
      expect(screen.queryByTestId("stream-note")).toBeNull();
      await act(() => vi.advanceTimersByTimeAsync(4000));
      expect(screen.queryByTestId("stream-note")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("a call written before any word is named too (#1541)", async () => {
    const { api, emit } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "make it" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    act(() => emit({ type: "tool_call_progress", message_id: "id-3", name: "artifact_create", bytes: 700 }));
    expect((await screen.findByTestId("stream-note")).textContent).toContain("Writing the artifact…");
    expect(screen.queryByTestId("run-progress")).toBeNull();
  });

  it("reasoning the model sends is shown collapsed under the answer, and a finished answer says what it did (#1544)", async () => {
    const { api, emit, msgs } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "look it up" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    // The model thinks: the line says so and the notes are there, closed.
    act(() => emit({ type: "reasoning_delta", message_id: "id-3", text: "The user wants a lookup. " }));
    act(() => emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Looking." }));
    act(() => emit({ type: "reasoning_delta", message_id: "id-3", text: "Now the second thought." }));
    expect((await screen.findByTestId("stream-note")).textContent).toContain("Thinking…");
    const notes = screen.getByTestId("reasoning") as HTMLDetailsElement;
    expect(notes.open).toBe(false);
    expect(screen.getByText("The model's notes, not checked")).toBeTruthy();
    fireEvent.click(screen.getByText("Reasoning"));
    await waitFor(() =>
      expect(screen.getByTestId("reasoning-text").textContent).toBe("The user wants a lookup. \n\nNow the second thought."),
    );
    // One tool call, then the answer ends: what it did is a closed line under it.
    act(() => emit({ type: "tool_call_started", message_id: "id-3", call_id: "c1", name: "search_chats", arguments: {} }));
    act(() => emit({ type: "tool_call_finished", message_id: "id-3", call_id: "c1", is_error: false, summary: "Found 2 chats", failure: null }));
    expect(screen.queryByTestId("what-it-did")).toBeNull();
    const answer = [...msgs.values()][0]!.at(-1)!;
    answer.content = [{ type: "text", text: "Looking." }];
    answer.status = "complete";
    answer.tool_calls = [{ id: "c1", name: "search_chats", arguments: {} }];
    act(() => emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: doneUsage }));
    const did = await screen.findByTestId("what-it-did");
    expect((did as HTMLDetailsElement).open).toBe(false);
    expect(screen.getByTestId("what-it-did-summary").textContent).toMatch(/^Used 1 tool/);
    // The notes are still there, still open, after the saved messages were read again.
    await waitFor(() => expect(screen.getByTestId("reasoning-text").textContent).toContain("second thought"));
    expect((screen.getByTestId("reasoning") as HTMLDetailsElement).open).toBe(true);
  });

  it("reasoning is shown even when animation frames don't run, as in a hidden window (#1544)", async () => {
    // A hidden or minimised window never calls frame callbacks: the reasoning must not wait for one.
    const frame = vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 1);
    try {
      const { api, emit } = fakeApi();
      render(<App api={api} />);
      const box = await screen.findByLabelText("Message");
      fireEvent.change(box, { target: { value: "think" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await screen.findByTestId("run-progress");
      act(() => emit({ type: "reasoning_delta", message_id: "id-3", text: "First. " }));
      act(() => emit({ type: "reasoning_delta", message_id: "id-3", text: "Second." }));
      expect(screen.queryByTestId("reasoning")).toBeNull();
      expect(frame).toHaveBeenCalled();
      fireEvent.click(await screen.findByText("Reasoning", {}, { timeout: 2000 }));
      expect((await screen.findByTestId("reasoning-text")).textContent).toBe("First. Second.");
    } finally {
      frame.mockRestore();
    }
  });

  it("a retry shows its answer's progress at once, and a second press meanwhile does nothing", async () => {
    const { api, emit, msgs } = fakeApi();
    let started = 0;
    let stops = 0;
    api.stopGeneration = async () => {
      stops += 1;
      return true;
    };
    api.regenerate = async (cid) => {
      started += 1;
      const list = msgs.get(cid) ?? [];
      const old = list[list.length - 1]!;
      // The new answer exists and has said nothing yet (the model is still loading).
      const next = { ...old, id: "id-9", content: [{ type: "text" as const, text: "" }], status: "streaming" as const };
      return structuredClone({ user_message: null, assistant_message: next, title: null, skill: null, grants_reset: false });
    };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    // The answer finishes: in the store (what a reload reads) and on the stream.
    const answer = [...msgs.values()][0]!.at(-1)!;
    answer.content = [{ type: "text", text: "Hello" }];
    answer.status = "complete";
    act(() => emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hello" }));
    act(() => emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: doneUsage }));
    const retry = await screen.findByRole("button", { name: "Retry" });
    // A double click: both presses land before the screen has re-rendered.
    act(() => {
      fireEvent.click(retry);
      fireEvent.click(retry);
    });
    expect(await screen.findByTestId("run-progress")).toBeTruthy();
    // The button is gone while it runs, so a later press can't start another.
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(started).toBe(1);
    // The retry's model loads: its row says so, then moves on.
    act(() => emit({ type: "model_loading", message_id: "id-9", model: "local:dev-fake" }));
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("loading");
    act(() => emit({ type: "model_loaded", message_id: "id-9" }));
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("waiting");
    // The message box's stop is there from the first moment of the retry and ends it; the row has none.
    expect(screen.queryByTestId("run-stop")).toBeNull();
    fireEvent.click(screen.getByTestId("stop-button"));
    await waitFor(() => expect(stops).toBe(1));
  });

  it("a late refresh of the failed answer doesn't wipe the retry that has started since (#1562)", async () => {
    const { api, emit, msgs } = fakeApi();
    api.regenerate = async (cid) => {
      const list = msgs.get(cid) ?? [];
      const old = list[list.length - 1]!;
      const next = { ...old, id: "id-9", content: [{ type: "text" as const, text: "" }], status: "streaming" as const };
      return structuredClone({ user_message: null, assistant_message: next, title: null, skill: null, grants_reset: false });
    };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    const answer = [...msgs.values()][0]!.at(-1)!;
    answer.content = [{ type: "text", text: "Hello" }];
    answer.status = "complete";
    // The read of the saved answer after it ends is slow: it takes the store as it is now and
    // answers only when told to.
    const read = api.listMessages;
    let release: () => void = () => {};
    const slow = new Promise<void>((r) => {
      release = r;
    });
    api.listMessages = async (cid) => {
      const snapshot = structuredClone(await read(cid));
      await slow;
      return snapshot;
    };
    act(() => emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hello" }));
    act(() => emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: doneUsage }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    expect(await screen.findByTestId("run-progress")).toBeTruthy();
    act(() => emit({ type: "model_loading", message_id: "id-9", model: "local:dev-fake" }));
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("loading");
    // The old read now arrives: it is about an answer that has been replaced.
    await act(async () => {
      release();
      await slow;
    });
    await act(async () => {});
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("loading");
    expect(screen.getAllByTestId("message-assistant")).toHaveLength(1);
    expect(screen.getByTestId("message-assistant").getAttribute("data-status")).toBe("streaming");
  });

  it("a send refused for pictures the model can't read shows the window's own words, not the engine's (#2079)", async () => {
    const { api } = fakeApi();
    let code = "no_vision_chat";
    api.sendMessage = async () => {
      throw { code, message: "the engine's words" };
    };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByText(
      "This chat has pictures, and this model can't read them. Choose a model that can, or start a new chat.",
    );
    code = "no_vision";
    fireEvent.change(box, { target: { value: "hi again" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByText("This model can't read pictures. Choose a model that can, or remove the pictures.");
    expect(screen.queryByText("the engine's words")).toBeNull();
  });

  it("a retry refused as busy loads and shows the answer that is running, with Stop, not an error", async () => {
    const { api, emit, msgs } = fakeApi();
    // Another window started an answer for this chat meanwhile.
    api.regenerate = async (cid) => {
      const list = msgs.get(cid) ?? [];
      const last = list[list.length - 1];
      if (last !== undefined) last.status = "streaming";
      throw { code: "busy", message: "An answer is already streaming in this chat." };
    };
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    // The answer finishes: in the store (what a reload reads) and on the stream.
    const answer = [...msgs.values()][0]!.at(-1)!;
    answer.content = [{ type: "text", text: "Hello" }];
    answer.status = "complete";
    act(() => emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hello" }));
    act(() => emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: doneUsage }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByTestId("message-assistant").getAttribute("data-status")).toBe("streaming"));
    expect(screen.getByRole("button", { name: "Stop answer" })).toBeTruthy();
    expect(screen.queryByText("An answer is already streaming in this chat.")).toBeNull();
  });

  describe("Retry keeps the answer before it, and Retry with another model", () => {
    const usage = { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 };

    /** Opens the arrow's menu the way a keyboard does. */
    async function openRetryMenu() {
      const arrow = await screen.findByRole("button", { name: "Retry with another model" });
      arrow.focus();
      fireEvent.keyDown(arrow, { key: "Enter" });
      return screen.findByRole("menu");
    }

    /** A chat with one finished answer ("Hello") and a second model to retry with. */
    async function answered(tweak?: (api: Api) => void) {
      const f = fakeApi();
      tweak?.(f.api);
      const list = f.api.listModels;
      f.api.listModels = async () => {
        const c = await list();
        return {
          ...c,
          models: [
            ...c.models,
            { model_ref: "byok:openai:gpt-5", label: "gpt-5", source: "byok", capabilities: ["chat"], available: true, note: null, thinking_levels: [], thinking_always_on: false },
          ],
        };
      };
      render(<App api={f.api} />);
      const box = await screen.findByLabelText("Message");
      fireEvent.change(box, { target: { value: "hi" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await screen.findByTestId("run-progress");
      const answer = [...f.msgs.values()][0]!.at(-1)!;
      answer.content = [{ type: "text", text: "Hello" }];
      answer.status = "complete";
      answer.model = "local:dev-fake";
      act(() => f.emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hello" }));
      act(() => f.emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage }));
      await screen.findByRole("button", { name: "Retry" });
      return { ...f, answer };
    }

    it("shows the new answer as version 2 of 2, and the arrows go back to the first", async () => {
      const { api, msgs, emit, answer } = await answered();
      const [q] = [...msgs.values()][0]!;
      const second: StoredMessage = { ...answer, id: "a2", status: "streaming", content: [], versions: { index: 2, count: 2, previous: answer.id, next: null } };
      api.regenerate = async (cid) => {
        const list = msgs.get(cid) ?? [];
        list.splice(1, 1, { ...second });
        return { user_message: null, assistant_message: second, title: null, skill: null, grants_reset: false };
      };
      let chosen: string | null = null;
      api.chooseVersion = async (_c, id) => {
        chosen = id;
        const list = msgs.get(q!.conversation_id) ?? [];
        list.splice(1, 1, { ...answer, versions: { index: 1, count: 2, previous: null, next: "a2" } });
        return null;
      };
      fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
      await screen.findByTestId("run-progress");
      // The new version is said politely, as a switch is.
      await waitFor(() => expect(screen.getAllByRole("status").some((el) => /^Answer 2 of 2/.test(el.textContent ?? ""))).toBe(true));
      const second2 = [...msgs.values()][0]!.at(-1)!;
      second2.content = [{ type: "text", text: "Hi again" }];
      second2.status = "complete";
      act(() => emit({ type: "text_delta", message_id: "a2", offset: 0, text: "Hi again" }));
      act(() => emit({ type: "done", message_id: "a2", finish_reason: "stop", usage }));
      expect(await screen.findByText("2 of 2")).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Previous answer" }));
      await waitFor(() => expect(chosen).toBe(answer.id));
      expect(await screen.findByText("1 of 2")).toBeTruthy();
      expect(screen.getByText("Hello")).toBeTruthy();
      // Focus stays on the arrow used, though there is no earlier version to go to now.
      await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Previous answer" })));
      await waitFor(() => expect(screen.getAllByRole("status").some((el) => /^Answer 1 of 2/.test(el.textContent ?? ""))).toBe(true));
    });

    it("says nothing about replacing or keeping the answer until it is known whether versions are on", async () => {
      await answered((api) => {
        api.chatVersions = () => new Promise(() => undefined);
      });
      const menu = await openRetryMenu();
      expect(within(menu).getByText("Retry with")).toBeTruthy();
      expect(within(menu).queryByText(/Replaces the answer/)).toBeNull();
      expect(within(menu).queryByText(/stays as an earlier version/)).toBeNull();
    });

    it("has no arrows while an answer has one version", async () => {
      await answered();
      expect(screen.queryByRole("button", { name: "Previous answer" })).toBeNull();
      expect(screen.queryByText(/ of \d/)).toBeNull();
    });

    it("Retry with another model answers once with it, and the chat keeps its model", async () => {
      const { api, modelCalls } = await answered();
      const asked: (string | undefined)[] = [];
      api.regenerate = async (_cid, _on, model) => {
        asked.push(model);
        throw { code: "busy", message: "An answer is already streaming in this chat." };
      };
      const menu = await openRetryMenu();
      // Versions on: the old answer is kept, and the menu says so.
      expect(within(menu).getByText(/stays as an earlier version/)).toBeTruthy();
      expect(within(menu).getByText(/The chat keeps its own model/)).toBeTruthy();
      expect(within(menu).getByText(/This answer's model/)).toBeTruthy();
      fireEvent.click(within(menu).getByRole("menuitem", { name: /gpt-5/ }));
      await waitFor(() => expect(asked).toEqual(["byok:openai:gpt-5"]));
      expect(modelCalls.filter(([, ref]) => ref === "byok:openai:gpt-5")).toEqual([]);
    });

    it("a cloud model that needs consent asks, and the retry runs once it is given", async () => {
      const { api } = await answered();
      const asked: (string | undefined)[] = [];
      api.regenerate = async (_cid, _on, model) => {
        asked.push(model);
        if (asked.length === 1) {
          throw { code: "consent_needed", message: "This chat has content from Gmail.", consent: { server_id: "gmail", name: "Gmail" } };
        }
        throw { code: "busy", message: "An answer is already streaming in this chat." };
      };
      api.setCloudConsent = async (_id, allowed) => ({ allowed, asked: true });
      fireEvent.click(within(await openRetryMenu()).getByRole("menuitem", { name: /gpt-5/ }));
      expect(await screen.findByText("Can Gmail's content go to your cloud chat model?")).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Allow cloud models" }));
      await waitFor(() => expect(asked).toEqual(["byok:openai:gpt-5", "byok:openai:gpt-5"]));
    });

    it("a refused retry says why", async () => {
      const { api } = await answered();
      api.regenerate = async () => {
        throw { code: "missing_key", message: "Add your OpenAI key first.", recovery: [] };
      };
      fireEvent.click(within(await openRetryMenu()).getByRole("menuitem", { name: /gpt-5/ }));
      expect(await screen.findByText("Add your OpenAI key first.")).toBeTruthy();
    });

    it("keeps the arrows when the shown answer has no text", async () => {
      const { api, msgs, emit, answer } = await answered();
      const empty: StoredMessage = { ...answer, id: "a2", status: "error", content: [], error: "The model failed.", versions: { index: 2, count: 2, previous: answer.id, next: null } };
      api.regenerate = async (cid) => {
        const list = msgs.get(cid) ?? [];
        list.splice(1, 1, { ...empty });
        return { user_message: null, assistant_message: { ...empty, status: "streaming" }, title: null, skill: null, grants_reset: false };
      };
      fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
      await screen.findByTestId("run-progress");
      act(() => emit({ type: "error", message_id: "a2", message: "The model failed.", recovery: [] }));
      expect(await screen.findByText("2 of 2")).toBeTruthy();
      expect(screen.getByRole("button", { name: "Previous answer" })).toBeTruthy();
    });

    it("with versions off the menu says it replaces the answer", async () => {
      const { api } = await answered();
      api.chatVersions = async () => ({ on: false, max: 20, behind: [], forks: [] });
      act(() => {
        window.dispatchEvent(new Event("focus"));
      });
      await waitFor(async () => expect(within(await openRetryMenu()).getByText(/Replaces the answer. This chat switches to the model you choose/)).toBeTruthy());
    });
  });

  it("keeps the prompt when sending fails", async () => {
    const { api } = fakeApi();
    api.sendMessage = async () => {
      throw { code: "busy", message: "An answer is already streaming in this chat." };
    };
    render(<App api={api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "keep me" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByText("An answer is already streaming in this chat.")).toBeTruthy();
    expect(box.value).toBe("keep me");
  });

  it("a cloud model refused for a service's content offers to allow it, and nothing is sent by itself", async () => {
    const { api } = fakeApi();
    let sent = 0;
    api.sendMessage = async () => {
      sent++;
      throw {
        code: "consent_needed",
        message: "This chat has content from Gmail. Allow Gmail's content to go to cloud models in Settings › Tools › Gmail, or choose a local model.",
        consent: { server_id: "gmail", name: "Gmail" },
      };
    };
    const asked: [string, boolean][] = [];
    api.setCloudConsent = async (id, allowed) => (asked.push([id, allowed]), { allowed, asked: true });
    render(<App api={api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.click(await screen.findByRole("button", { name: "Allow Gmail's content for cloud models" }));
    expect(await screen.findByText("Can Gmail's content go to your cloud chat model?")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow cloud models" }));
    await waitFor(() => expect(asked).toEqual([["gmail", true]]));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Choose local model" })).toBeNull());
    expect(sent).toBe(1);
    expect(box.value).toBe("hi");
  });

  it("Export chat… saves the chat and says where; closing the folder dialog says nothing", async () => {
    const { api } = fakeApi();
    const c = await api.createConversation();
    const asked: string[] = [];
    let answer: ChatExportResult = { status: "saved", place: "Documents", made_safe: false, skipped: 0 };
    api.exportChat = async (id) => {
      asked.push(id);
      return answer;
    };
    render(<App api={api} />);
    await chatMenuItem("New chat", "Export chat…");
    expect(await screen.findByText("Saved “New chat” in Documents")).toBeTruthy();
    expect(asked).toEqual([c.id]);
    answer = { status: "cancelled", place: null, made_safe: false, skipped: 0 };
    await chatMenuItem("New chat", "Export chat…");
    await waitFor(() => expect(asked.length).toBe(2));
    expect(screen.queryByText(/Couldn't export/)).toBeNull();
  });

  it("Export chat… says when a file name was changed, and why an export was refused", async () => {
    const { api } = fakeApi();
    await api.createConversation();
    let answer: ChatExportResult | Error = { status: "saved", place: "Desktop", made_safe: true, skipped: 0 };
    api.exportChat = async () => {
      if (answer instanceof Error) throw answer;
      return answer;
    };
    render(<App api={api} />);
    await chatMenuItem("New chat", "Export chat…");
    expect(await screen.findByText("Saved “New chat” in Desktop. A file name was changed to be safe")).toBeTruthy();
    answer = new Error("An answer is still being written. Export the chat when it has finished.");
    await chatMenuItem("New chat", "Export chat…");
    expect(await screen.findByText(/Couldn't export the chat.*still being written/)).toBeTruthy();
  });

  it("Export chat… says when artifacts were left out, so nothing is dropped quietly", async () => {
    const { api } = fakeApi();
    await api.createConversation();
    api.exportChat = async () => ({ status: "saved", place: "Desktop", made_safe: false, skipped: 2 });
    render(<App api={api} />);
    await chatMenuItem("New chat", "Export chat…");
    expect(await screen.findByText(/Saved “New chat” in Desktop\. 2 artifacts weren't exported.*chat\.md lists them/)).toBeTruthy();
  });

  it("an incognito chat's menu has no Export chat…, so no copy on disk outlasts it", async () => {
    const { api } = fakeApi();
    await api.createConversation();
    const [c] = await api.listConversations();
    c!.incognito = true;
    render(<App api={api} />);
    await chatMenu("New chat");
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).not.toContain("Export chat…");
  });

  describe("Incognito chat", () => {
    it("asks once what incognito means; Cancel starts nothing, and the answer is remembered", async () => {
      const { api, convs } = fakeApi();
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      const note = await screen.findByRole("alertdialog", { name: "Start an incognito chat?" });
      expect(note.textContent).toMatch(/deleted for good/);
      expect(note.textContent).toMatch(/still receive what you send/);
      fireEvent.click(within(note).getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
      expect(convs).toEqual([]);
      expect((await api.getSettings()).incognito_intro_seen).not.toBe(true);

      fireEvent.click(screen.getByTestId("new-incognito-chat"));
      const again = await screen.findByRole("alertdialog", { name: "Start an incognito chat?" });
      // The confirm button is held for a moment against a double click.
      const start = within(again).getByRole("button", { name: "Start incognito chat" });
      await waitFor(() => expect((start as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(start);
      expect(await screen.findByTestId("incognito-banner")).toBeTruthy();
      // The banner is a named region with its text announced as a status, and the field is ready.
      const region = screen.getByRole("region", { name: "Incognito chat" });
      expect(within(region).getByRole("status").textContent).toMatch(/deleted for good/);
      await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Message")));
      expect(convs.map((c) => c.incognito)).toEqual([true]);
      expect((await api.getSettings()).incognito_intro_seen).toBe(true);
      // The row says so to everyone, including a screen reader.
      expect(within(screen.getByTestId("conversation-item")).getByText("Incognito chat:")).toBeTruthy();

      // The next one starts at once.
      fireEvent.click(screen.getByTestId("new-incognito-chat"));
      await waitFor(() => expect(convs.length).toBe(2));
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });

    it("is deleted for good when another chat is opened, and not when it is opened again", async () => {
      const { api, convs, discarded } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      const plain = await api.createConversation();
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      const secret = convs.find((c) => c.incognito);
      expect(secret).toBeDefined();
      // Opening the same chat again keeps it.
      fireEvent.click(screen.getAllByTestId("conversation-item").find((b) => b.textContent?.includes("Incognito chat:"))!);
      expect(discarded).toEqual([]);
      // Opening another one deletes it, and the banner goes with it.
      fireEvent.click(screen.getAllByTestId("conversation-item").find((b) => !b.textContent?.includes("Incognito"))!);
      await waitFor(() => expect(discarded).toEqual([secret!.id]));
      await waitFor(() => expect(screen.queryByTestId("incognito-banner")).toBeNull());
      expect(convs.map((c) => c.id)).toEqual([plain.id]);
    });

    it("starting another incognito chat deletes the one that was open", async () => {
      const { api, convs, discarded } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      const first = convs[0]!.id;
      fireEvent.click(screen.getByTestId("new-incognito-chat"));
      await waitFor(() => expect(discarded).toEqual([first]));
      expect(convs.length).toBe(1);
      expect(convs[0]!.id).not.toBe(first);
    });

    it("says a deletion that fails again for another reason, and not the same reason twice", async () => {
      const { api } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      let reason = "The answer is still being stopped.";
      api.discardIncognitoChat = async () => {
        throw { code: "busy", message: reason };
      };
      fireEvent.click(screen.getByTestId("new-chat"));
      expect(await screen.findAllByText(/still being stopped/)).not.toHaveLength(0);
      reason = "Couldn't delete the chat completely: its files.";
      fireEvent.click(screen.getByTestId("new-chat"));
      expect(await screen.findAllByText(/completely: its files/)).not.toHaveLength(0);
    });

    it("is deleted for good when New chat is chosen, and says so if that fails", async () => {
      const { api, discarded } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      fireEvent.click(screen.getByTestId("new-chat"));
      await waitFor(() => expect(discarded.length).toBe(1));
      expect(screen.queryByTestId("incognito-banner")).toBeNull();

      api.discardIncognitoChat = async () => {
        throw new Error("The files couldn't be removed");
      };
      fireEvent.click(screen.getByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      fireEvent.click(screen.getByTestId("new-chat"));
      expect(await screen.findByText(/Couldn't delete the incognito chat\. .*files couldn't be removed/)).toBeTruthy();
    });

    it("tries a failed deletion again when another chat is opened, and a chat already gone is no error", async () => {
      const { api, convs, discarded } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      const secret = convs[0]!.id;
      const real = api.discardIncognitoChat;
      let fail = true;
      api.discardIncognitoChat = async (id) => {
        if (fail) throw { code: "failed", message: "Couldn't delete the chat completely: its files." };
        return real(id);
      };
      fireEvent.click(screen.getByTestId("new-chat"));
      expect(await screen.findByText(/Couldn't delete the incognito chat/)).toBeTruthy();
      expect(discarded).toEqual([]);
      // Any chat opened afterwards tries again, and a retry that fails again stays quiet.
      fireEvent.click(screen.getByTestId("new-chat"));
      await waitFor(() => expect(screen.getAllByText(/Couldn't delete the incognito chat/).length).toBeGreaterThan(0));
      await new Promise((r) => setTimeout(r, 50));
      const told = screen.getAllByText(/Couldn't delete the incognito chat/).length;
      fireEvent.click(screen.getByTestId("new-chat"));
      await new Promise((r) => setTimeout(r, 50));
      expect(screen.getAllByText(/Couldn't delete the incognito chat/).length).toBe(told);
      fail = false;
      fireEvent.click(screen.getByTestId("new-chat"));
      await waitFor(() => expect(discarded).toEqual([secret]));

      // One that is gone already (deleted elsewhere) is not an error.
      fireEvent.click(screen.getByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      let asked = 0;
      api.discardIncognitoChat = async (id) => {
        asked++;
        throw { code: "not_found", message: `conversation ${id}` };
      };
      fireEvent.click(screen.getByTestId("new-chat"));
      await waitFor(() => expect(asked).toBe(1));
      await new Promise((r) => setTimeout(r, 30));
      // The reason of the not_found error would be in a toast; there is none.
      expect(screen.queryByText(/conversation /)).toBeNull();
      // And it is not asked about again.
      fireEvent.click(screen.getByTestId("new-chat"));
      await new Promise((r) => setTimeout(r, 30));
      expect(asked).toBe(1);
    });

    it("is not deleted when the chat that replaces it fails to load", async () => {
      const { api, discarded } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      await api.createConversation();
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      let loads = 0;
      api.listMessages = async () => {
        loads++;
        throw new Error("boom");
      };
      fireEvent.click(screen.getAllByTestId("conversation-item").find((b) => !b.textContent?.includes("Incognito"))!);
      await waitFor(() => expect(loads).toBe(1));
      await new Promise((r) => setTimeout(r, 30));
      expect(discarded).toEqual([]);
      expect(screen.getByTestId("incognito-banner")).toBeTruthy();
    });

    it("has no Move to project in its menu", async () => {
      const { api } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      await chatMenu("New chat");
      const items = (await screen.findAllByRole("menuitem")).map((i) => i.textContent);
      // Pin is there but off, with the reason; Move to project is not offered at all.
      expect(items).toEqual(["PinIncognito chats can't be pinned", "Rename", "Delete"]);
    });

    it("Delete in its menu deletes it for good, with no Undo", async () => {
      const { api, convs, discarded } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      await screen.findByTestId("incognito-banner");
      await chatMenuItem("New chat", "Delete");
      expect(await screen.findByText("Deleted the incognito chat for good")).toBeTruthy();
      expect(discarded.length).toBe(1);
      expect(convs).toEqual([]);
      expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    });
  });

  it("deletes a chat at once and restores it with undo", async () => {
    const { api } = fakeApi();
    await api.createConversation();
    let deletes = 0;
    let restores = 0;
    const del = api.deleteConversation;
    const res = api.restoreConversation;
    api.deleteConversation = async (id) => {
      deletes++;
      return del(id);
    };
    api.restoreConversation = async (id) => {
      restores++;
      return res(id);
    };
    render(<App api={api} />);
    await chatMenuItem("New chat", "Delete");
    expect(await screen.findByText("Deleted “New chat”")).toBeTruthy();
    expect(deletes).toBe(1);
    await waitFor(() => expect(screen.queryByRole("button", { name: "More actions for “New chat”" })).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: "More actions for “New chat”" })).toBeTruthy();
    expect(restores).toBe(1);
    expect(deletes).toBe(1);
  });

  it("Settings › Models sets the thinking level for new chats from the levels of the New chats model (#1548)", async () => {
    const { api } = fakeApi();
    const list = api.listModels;
    api.listModels = async () => {
      const c = await list();
      return {
        ...c,
        models: c.models.map((m) => ({ ...m, thinking_levels: ["off", "low", "high"] as ThinkingLevel[] })),
      };
    };
    render(<App api={api} />);
    await openSettings("Models");
    const row = await screen.findByRole("combobox", { name: "Thinking level for new chats" });
    expect(row.textContent).toContain("Auto");
    row.focus();
    fireEvent.keyDown(row, { key: "ArrowDown" });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Auto", "Off", "Low", "High"]);
    fireEvent.click(screen.getByRole("option", { name: "Low" }));
    await waitFor(async () => expect((await api.getSettings()).default_thinking).toBe("low"));
    // Back to Auto removes the setting.
    const again = screen.getByRole("combobox", { name: "Thinking level for new chats" });
    again.focus();
    fireEvent.keyDown(again, { key: "ArrowDown" });
    fireEvent.click(screen.getByRole("option", { name: "Auto" }));
    await waitFor(async () => expect((await api.getSettings()).default_thinking).toBeUndefined());
  });

  it("Settings › Models has no thinking row when the New chats model has no levels (#1548)", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("Models");
    await screen.findByRole("tab", { name: "On this device" });
    expect(screen.queryByRole("combobox", { name: "Thinking level for new chats" })).toBeNull();
    // The pickers for tasks are gone from Settings: each task's model is chosen in a chat's model menu.
    expect(screen.queryByText("Model for each task")).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Chat" })).toBeNull();
  });

  it("recommended catalogue models carry a Recommended chip, from the catalogue's flag", async () => {
    const f = fakeApi();
    f.localRows[0]!.recommended = true;
    render(<App api={f.api} />);
    await openSettings("Models");
    const rows = await screen.findAllByTestId("local-model-row");
    expect(within(rows[0]!).getByText("Recommended")).toBeTruthy();
    expect(rows.slice(1).every((r) => within(r).queryByText("Recommended") === null)).toBe(true);
  });

  it("several chat models and no choice: the chat asks for one, never an automatic pick", async () => {
    const { api } = fakeApi();
    await api.updateSettings({ slots: {}, telemetry_enabled: false, ai_notice_seen: true });
    const list = api.listModels;
    api.listModels = async () => {
      const c = await list();
      const other = { model_ref: "local:m1", label: "Tiny Model · Q4_K_M", source: "local" as const, capabilities: ["chat" as const], available: true, note: null, thinking_levels: [], thinking_always_on: false };
      return { ...c, models: [...c.models, other] };
    };
    render(<App api={api} />);
    expect(await screen.findByText("Choose a model for Chat.")).toBeTruthy();
    // The notice and the composer both say so, each with a button to the picker.
    expect(screen.getByLabelText("Message").getAttribute("placeholder")).toBe("Choose a model for Chat to start chatting");
    const buttons = screen.getAllByRole("button", { name: "Choose a model" });
    expect(buttons).toHaveLength(2);
    // The choice is made in the chat's own model menu, not in Settings.
    fireEvent.click(buttons[0]!);
    expect(await screen.findByRole("menu", { name: "Model for this chat" })).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Chat" })).toBeNull();
    expect(document.body.textContent).not.toContain("automatically");
  });

  // Provider rows (#1138): one row per model, the warning once per provider, the menu named for what it does.
  it("a provider's models: one note for the provider, a search line per model, and a reminder only once it is on", async () => {
    const f = fakeApi();
    const { api } = f;
    await api.updateSettings({ slots: {}, telemetry_enabled: false, ai_notice_seen: true });
    const list = api.listModels;
    const claude = (id: string, label: string, available = true) => ({
      model_ref: `byok:anthropic:${id}`,
      label: `Anthropic · ${label}`,
      source: "byok" as const,
      capabilities: ["chat" as const],
      available,
      note: available ? null : "Not in this build yet",
      thinking_levels: [],
      thinking_always_on: false,
    });
    api.listModels = async () => {
      const c = await list();
      return {
        ...c,
        models: [...c.models, claude("a", "Claude A"), claude("b", "Claude B"), claude("c", "Claude C", false)],
        providers: [{ id: "anthropic", name: "Anthropic", key: "saved" as const, models_error: null, models_listing: false }],
      };
    };
    render(<App api={api} />);
    await openSettings("Models");
    fireEvent.click(await screen.findByRole("tab", { name: "Providers" }));
    fireEvent.click(await screen.findByRole("button", { name: "Models of Anthropic" }));
    const rows = await screen.findAllByTestId("provider-model");
    expect(rows).toHaveLength(3);
    // The warning is said once, above the list, not under each model.
    const note = "Turn on Search the web for a model and Anthropic searches the web for its chats.";
    expect(screen.getAllByText(new RegExp(`^${note}`.replace(/\./g, "\\.")))).toHaveLength(1);
    expect(screen.getAllByText(/instructions planted on a page/)).toHaveLength(1);
    expect(screen.getByText("Models that search the web.")).toBeTruthy();
    // Each usable model has its own switch, and the label is in its row.
    const a = within(rows[0]!);
    const sw = await a.findByRole("switch", { name: "Search the web with Claude A" });
    expect(await within(rows[1]!).findByRole("switch", { name: "Search the web with Claude B" })).toBeTruthy();
    // The switch is in the model's row, not inside its name column.
    expect(sw.closest(".model-row-name")).toBeNull();
    expect(sw.closest("[data-testid=provider-model]")).toBe(rows[0]);
    // A model that isn't usable has no switch.
    expect(within(rows[2]!).queryByRole("switch")).toBeNull();
    // The rows have no "default" control: the task of a model is chosen in a chat's model menu.
    expect(within(rows[0]!).queryByRole("button", { name: /default|Use for/i })).toBeNull();
    // No reminder while off; one line once on, tied to the switch.
    expect(screen.queryByText(/unchecked/)).toBeNull();
    fireEvent.click(sw);
    const line = await a.findByText("Pages it finds go straight to Claude A, unchecked. Tools that act still ask you first.");
    expect(sw.getAttribute("aria-describedby")).toBe(line.id);
    expect(within(rows[1]!).queryByText(/unchecked/)).toBeNull();
    expect(screen.getAllByText(/instructions planted on a page/)).toHaveLength(1);
  });

  it("shows models and settings with telemetry off", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("Models");
    expect(await screen.findByRole("tab", { name: "On this device" })).toBeTruthy();
    // On this device is the first tab; the models folder is shown there.
    expect(screen.getByRole("tab", { name: "On this device" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByText("Downloaded models are stored in /tmp/models")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Providers" }));
    // The data-flow sentence once for all providers, not under every key.
    expect(screen.getAllByText(/sent to that provider under your account/)).toHaveLength(1);
    // The key is set in a dialog from the row's key icon.
    fireEvent.click(await screen.findByRole("button", { name: "Set key for OpenAI" }));
    const key = (await screen.findByLabelText("OpenAI")) as HTMLInputElement;
    expect(key.type).toBe("password");
    fireEvent.click(screen.getByRole("button", { name: "Save key" }));
    expect(await screen.findByText("Paste the key first.")).toBeTruthy();
    expect(key.getAttribute("aria-invalid")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    // Privacy is on About, not General (the owner asked for About to be its own tab).
    settingsSection("General");
    expect(await screen.findByRole("heading", { level: 1, name: "General" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Privacy" })).toBeNull();
    expect(screen.queryByText("Where your data goes")).toBeNull();
    expect(screen.queryByRole("heading", { level: 2, name: "Version" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Check for updates/ })).toBeNull();
    settingsSection("About");
    expect(await screen.findByRole("heading", { level: 1, name: "About" })).toBeTruthy();
    expect(screen.getByText(/Read-only tools run without asking/)).toBeTruthy();
    // No inert telemetry switch; a plain statement instead (T-STORE-11).
    expect(await screen.findByText(/Almend collects no usage data/)).toBeTruthy();
    // The only switch in Settings is the Activity one (#897); none is for usage data.
    expect(screen.queryByRole("switch", { name: /usage|telemetry|analytics/i })).toBeNull();
    expect(screen.getByText("Where your data goes")).toBeTruthy();
  });

  it("Privacy says what docs/user/privacy.md says (#402)", async () => {
    // The repository's privacy.md, found from wherever the tests run.
    let dir = process.cwd();
    while (!existsSync(join(dir, "docs/user/privacy.md")) && dirname(dir) !== dir) dir = dirname(dir);
    const policy = readFileSync(join(dir, "docs/user/privacy.md"), "utf8");
    // The sentences Settings copies must still be in the policy, word for word.
    for (const line of [PROJECT_INSTRUCTIONS_SENT, DATA_FILES_SENT, NODE_TEXT]) expect(policy).toContain(line);
    // Every "Where your data goes" section of the policy has a row in Settings.
    const section = policy.split("## Where your data goes")[1]?.split("\n## ")[0] ?? "";
    expect(section).not.toBe("");
    const titles = [...section.matchAll(/^- \*\*(.+?)\.\*\*/gm)].map((m) => m[1]);
    expect(titles).toContain(NODE_TITLE);

    const { api, launch } = fakeApi();
    launch.mode = "self_update"; // the GitHub row shows only in a build that updates itself
    render(<App api={api} />);
    await openSettings("About");
    const list = await screen.findByRole("list", { name: "Where your data goes" });
    const rows = [...list.querySelectorAll(".row-title")].map((t) => t.textContent);
    expect(rows).toEqual(titles);
    expect(list.textContent).toContain(PROJECT_INSTRUCTIONS_SENT);
    expect(list.textContent).toContain(DATA_FILES_SENT);
    expect(within(list).getByText(NODE_TEXT)).toBeTruthy();
  });

  it("deletes all local data only after a confirm, and cancel changes nothing", async () => {
    const { api } = fakeApi();
    let calls = 0;
    let fail = true;
    api.deleteAllLocalData = async () => {
      calls++;
      if (fail) throw { code: "partial", message: "Some data could not be deleted: keys in the system keychain. Try again." };
      return null;
    };
    render(<App api={api} />);
    await openSettings("General");
    const trigger = await screen.findByRole("button", { name: "Delete all local data" });

    fireEvent.click(trigger);
    const dialog = await screen.findByRole("alertdialog", { name: "Delete all local data?" });
    expect(dialog.textContent).toContain("can't be undone");
    await waitFor(() => expect(dialog.textContent).toContain("4.2 GB"));
    expect(dialog.textContent).toContain("/tmp/models");
    expect(dialog.textContent).toContain("OpenAI key");
    // Focus starts on Cancel; the red button is armed only after a short guard.
    expect(document.activeElement?.textContent).toBe("Cancel");
    const confirm = screen.getByRole("button", { name: "Delete all data" }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
    fireEvent.click(confirm);
    expect(calls).toBe(0);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls).toBe(0);
    await waitFor(() => expect(document.activeElement).toBe(trigger));

    // Esc closes it too, and deletes nothing.
    fireEvent.click(trigger);
    const again = await screen.findByRole("alertdialog");
    fireEvent.keyDown(again, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls).toBe(0);

    fireEvent.click(trigger);
    const armed = (await screen.findByRole("button", { name: "Delete all data" })) as HTMLButtonElement;
    await waitFor(() => expect(armed.disabled).toBe(false), { timeout: 1500 });
    fireEvent.click(armed);
    // A partial failure stays in the dialog and says what is left.
    expect(await screen.findByText(/keys in the system keychain/)).toBeTruthy();
    expect(screen.getByRole("alertdialog")).toBeTruthy();

    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Delete all data" }));
    expect(await screen.findByText("All local data deleted")).toBeTruthy();
    expect(calls).toBe(2);
  });

  it("says the key goes with an encrypted database, that Almend restarts, and stays busy until it does", async () => {
    const { api } = fakeApi();
    const summary = api.localDataSummary;
    api.localDataSummary = async () => ({ ...(await summary()), encrypted: true });
    let calls = 0;
    api.deleteAllLocalData = async () => {
      calls++;
      return null;
    };
    render(<App api={api} />);
    await openSettings("General");
    fireEvent.click(await screen.findByRole("button", { name: "Delete all local data" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Delete all local data?" });
    await waitFor(() =>
      expect(dialog.textContent).toContain("Keys in your system keychain, including the key that opens your data: OpenAI key"),
    );
    expect(dialog.textContent).toContain("This can't be undone. Almend restarts to finish deleting. Your accounts");
    const armed = (await screen.findByRole("button", { name: "Delete all data" })) as HTMLButtonElement;
    await waitFor(() => expect(armed.disabled).toBe(false), { timeout: 1500 });
    fireEvent.click(armed);
    await waitFor(() => expect(calls).toBe(1));
    // The app restarts: no "deleted" toast and no reload, and the dialog can't be used again.
    await new Promise((r) => setTimeout(r, 900));
    expect(screen.queryByText("All local data deleted")).toBeNull();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    expect((screen.getByRole("button", { name: /Delete all data|Deleting/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("doesn't mention a key or a restart for a database that isn't encrypted", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("General");
    fireEvent.click(await screen.findByRole("button", { name: "Delete all local data" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Delete all local data?" });
    await waitFor(() => expect(dialog.textContent).toContain("OpenAI key"));
    expect(dialog.textContent).not.toContain("the key that opens your data");
    expect(dialog.textContent).not.toContain("restarts");
  });

  it("keeps the delete button disabled until it knows what will be deleted", async () => {
    const { api } = fakeApi();
    let finish: (() => void) | null = null;
    const summary = api.localDataSummary;
    api.localDataSummary = () =>
      new Promise((resolve) => {
        finish = () => void summary().then(resolve);
      });
    render(<App api={api} />);
    await openSettings("General");
    fireEvent.click(await screen.findByRole("button", { name: "Delete all local data" }));
    const confirm = (await screen.findByRole("button", { name: "Delete all data" })) as HTMLButtonElement;
    // Well past the 500 ms guard, still disabled: the list isn't known yet.
    await new Promise((r) => setTimeout(r, 700));
    expect(confirm.disabled).toBe(true);
    act(() => finish?.());
    await waitFor(() => expect(confirm.disabled).toBe(false));
  });

  it("opens on About when About was the page open last", async () => {
    try {
      localStorage.setItem("dn.settings", JSON.stringify({ section: "about" }));
      const { api } = fakeApi();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: /^Settings/ }));
      expect(await screen.findByRole("heading", { level: 1, name: "About" })).toBeTruthy();
      expect(screen.getByRole("heading", { level: 2, name: "Version" })).toBeTruthy();
      expect(screen.getByRole("heading", { level: 2, name: "Privacy" })).toBeTruthy();
    } finally {
      localStorage.removeItem("dn.settings");
    }
  });

  it("opens on General when the saved Settings page is unknown", async () => {
    try {
      localStorage.setItem("dn.settings", JSON.stringify({ section: "no-such-page" }));
      const { api } = fakeApi();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: /^Settings/ }));
      expect(await screen.findByRole("heading", { level: 1, name: "General" })).toBeTruthy();
    } finally {
      localStorage.removeItem("dn.settings");
    }
  });

  it("shows the build channel and commit on the About screen", async () => {
    const { api } = fakeApi();
    api.appInfo = async () => ({
      version: "0.1.0",
      dev_fake_model: false,
      data_dir: null,
      models_dir: null,
      commit: "1a2b3c4",
      channel: "preview",
      updates: "off",
    });
    render(<App api={api} />);
    await openSettings("About");
    expect(await screen.findByText("Preview build (unsigned), commit 1a2b3c4")).toBeTruthy();
  });

  it("asks to connect a model when none is available", async () => {
    const { api } = fakeApi();
    api.appInfo = async () => ({ version: "0.1.0", dev_fake_model: false, data_dir: null, models_dir: null, updates: "off" });
    render(<App api={api} />);
    expect(await screen.findByText(/No model connected/)).toBeTruthy();
    expect((screen.getByLabelText("Message") as HTMLTextAreaElement).disabled).toBe(true);
    expect(screen.getAllByRole("button", { name: "Connect a model" }).length).toBeGreaterThan(0);
    // The button is a deep link: it opens Models › On this device, even if another page was last.
    localStorage.setItem("dn.settings", JSON.stringify({ section: "skills" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Connect a model" })[0]!);
    expect(await screen.findByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "On this device" }).getAttribute("aria-selected")).toBe("true");
  });

  describe("the no-model notice follows what can answer, not only the Chat slot (#1664)", () => {
    const row = (ref: string, label: string, available: boolean) => ({
      model_ref: ref,
      label,
      source: ref.startsWith("local:") ? ("local" as const) : ("byok" as const),
      capabilities: ["chat" as const],
      available,
      note: null,
      thinking_levels: [],
      thinking_always_on: false,
    });
    const LOCAL = "local:qwen3-8b";
    const CLOUD = "byok:anthropic:claude-haiku-5-5";

    /** An app where `models` are listed, the Chat slot holds `slot`, and one chat has `own` as its model. */
    async function open(models: ReturnType<typeof row>[], slot: string, own: string | null) {
      const { api } = fakeApi();
      api.appInfo = async () => ({ version: "0.1.0", dev_fake_model: false, data_dir: null, models_dir: null, updates: "off" });
      await api.updateSettings({ slots: slot === "" ? {} : { chat: slot }, telemetry_enabled: false, ai_notice_seen: true });
      const list = api.listModels;
      api.listModels = async () => ({ ...(await list()), models, chat_model: null });
      const conv = await api.createConversation(null);
      if (own !== null) await api.setChatModel(conv.id, own);
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      await screen.findByLabelText("Message");
    }
    const composer = () => screen.getByLabelText("Message") as HTMLTextAreaElement;

    it("provider key only: a chat on that provider's model has no notice, the Chat slot's local model being missing", async () => {
      await open([row(LOCAL, "Qwen3 8B", false), row(CLOUD, "Anthropic · claude-haiku-5-5", true)], LOCAL, CLOUD);
      await waitFor(() => expect(composer().disabled).toBe(false));
      expect(screen.queryByText(/No model connected/)).toBeNull();
      expect(screen.queryByText("Choose a model for Chat.")).toBeNull();
    });

    it("an id the earlier version saved for the Chat slot and this one doesn't list blocks nothing, and Settings has no picker to show it in", async () => {
      const OLD = "local:hfcache/Qwen/Qwen3-30B-A3B-GGUF/Qwen3-30B-A3B-Q4_K_M";
      await open([row("local:qwen3-30b-a3b-q4_k_m", "Qwen3 30B A3B", true), row(CLOUD, "Anthropic · claude-haiku-5-5", true)], OLD, CLOUD);
      await waitFor(() => expect(composer().disabled).toBe(false));
      expect(screen.queryByText(/No model connected/)).toBeNull();
      await openSettings("Models");
      // "Model not found" is said in a chat's own model menu, for that chat's model (ModelTasks, #1667).
      await screen.findByRole("tab", { name: "On this device" });
      expect(screen.queryByRole("combobox", { name: "Chat" })).toBeNull();
    });

    it("local model only: no notice, and the composer is on", async () => {
      await open([row(LOCAL, "Qwen3 8B", true)], LOCAL, LOCAL);
      await waitFor(() => expect(composer().disabled).toBe(false));
      expect(screen.queryByText(/No model connected/)).toBeNull();
      expect(screen.queryByText("Choose a model for Chat.")).toBeNull();
    });

    it("both: a chat on the cloud model has no notice though the Chat slot is empty", async () => {
      await open([row(LOCAL, "Qwen3 8B", true), row(CLOUD, "Anthropic · claude-haiku-5-5", true)], "", CLOUD);
      await waitFor(() => expect(composer().disabled).toBe(false));
      expect(screen.queryByText(/No model connected/)).toBeNull();
      expect(screen.queryByText("Choose a model for Chat.")).toBeNull();
    });

    it("neither: nothing can answer, so it says no model is connected", async () => {
      await open([row(LOCAL, "Qwen3 8B", false), row(CLOUD, "Anthropic · claude-haiku-5-5", false)], LOCAL, null);
      expect(await screen.findByText(/No model connected/)).toBeTruthy();
      expect(composer().disabled).toBe(true);
    });

    it("a model can answer but the Chat slot's is gone and the chat has none of its own: it asks for a choice, not a download", async () => {
      await open([row(LOCAL, "Qwen3 8B", false), row(CLOUD, "Anthropic · claude-haiku-5-5", true)], LOCAL, null);
      expect(await screen.findByText("Choose a model for Chat.")).toBeTruthy();
      expect(screen.queryByText(/No model connected/)).toBeNull();
      expect(composer().disabled).toBe(true);
    });
  });

  it("shows an approval card with the exact arguments and never auto-allows", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    const prompt = (risk: ApprovalPrompt["risk"]): ApprovalPrompt => ({
      request_id: `r-${risk}`,
      scope: `conv:${c.id}`,
      capability_id: "mcp.files.write_file",
      title: "Write to notes/todo.md",
      description: "Replaces the file.",
      risk,
      policy: "ask_once_per_conversation",
      arguments: { path: "notes/todo.md", content: "milk" },
      requester: { kind: "model" },
    });
    act(() => f.approve({ type: "requested", prompt: prompt("low_write") }));
    const card = await screen.findByTestId("approval-card");
    expect(card.textContent).toContain('"path": "notes/todo.md"');
    expect(screen.getByText("Changes local data")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Allow 8 hours/ })).toBeTruthy();
    expect(f.responses).toEqual([]);
    // Keys in the first 500 ms after the card appears are ignored.
    fireEvent.keyDown(card, { key: "Enter", metaKey: true, ctrlKey: true });
    expect(f.responses).toEqual([]);
    await act(() => new Promise((r) => setTimeout(r, 550)));
    // ⌘↵ / Ctrl+↵ allows once.
    fireEvent.keyDown(card, { key: "Enter", metaKey: true, ctrlKey: true });
    await waitFor(() => expect(f.responses).toEqual([["r-low_write", "approve"]]));
    await waitFor(() => expect(screen.queryByTestId("approval-card")).toBeNull());

    // Destructive: no "always allow"; Esc denies.
    act(() => f.approve({ type: "requested", prompt: prompt("destructive") }));
    const card2 = await screen.findByTestId("approval-card");
    expect(screen.queryByRole("button", { name: /Allow 8 hours/ })).toBeNull();
    await act(() => new Promise((r) => setTimeout(r, 550)));
    fireEvent.keyDown(card2, { key: "Escape" });
    await waitFor(() => expect(f.responses[1]).toEqual(["r-destructive", "deny"]));
  });

  it("a tool that always asks offers Allow once and Deny only, and says why", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r-send",
          scope: `conv:${c.id}`,
          capability_id: "mcp.mail.send",
          title: "Send a message",
          description: "",
          risk: "external_write",
          policy: "ask_once_per_conversation",
          approval_required: true,
          arguments: { to: "a@example.com" },
          requester: { kind: "model" },
        },
      }),
    );
    const card = await screen.findByTestId("approval-card");
    expect(screen.queryByRole("button", { name: /Allow 8 hours/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Allow once/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Deny/ })).toBeTruthy();
    const why = screen.getByTestId("approval-why");
    expect(why.textContent).toContain("This tool always asks, and each use is recorded.");
    expect(card.getAttribute("aria-describedby")).toBe(why.id);
  });

  it("after the chat read outside content the call asks again, says why and names the sources", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r-post",
          scope: `conv:${c.id}`,
          capability_id: "mcp.chat.post_message",
          title: "Post to the team channel",
          description: "",
          risk: "external_write",
          policy: "ask_once_per_conversation",
          read: [
            { kind: "tool_server", name: "Work mail" },
            { kind: "document", name: "contract.pdf" },
          ],
          paused: "chat_grant",
          arguments: { text: "hi" },
          requester: { kind: "model" },
        },
      }),
    );
    const card = await screen.findByTestId("approval-card");
    expect(screen.queryByRole("button", { name: /Allow 8 hours/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Allow once/ })).toBeTruthy();
    const why = screen.getByTestId("approval-why");
    expect(why.textContent).toContain("This chat has read content from outside, so it asks first.");
    expect(why.textContent).toContain("paused for this call");
    expect(card.getAttribute("aria-describedby")).toBe(why.id);
    // The sources by name; nothing of what they said.
    expect(screen.getByTestId("approval-read").textContent).toContain("Tool server · Work mail");
    expect(screen.getByTestId("approval-read").textContent).toContain("Attached document · contract.pdf");
    expect(why.textContent).toContain("“Allow 8 hours” for this tool is paused");
  });

  it("a secret in the arguments or the result asks, says so, and offers Allow once and Deny only", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r-secret",
          scope: `conv:${c.id}`,
          capability_id: "mcp.files.read_file",
          title: "Let the result of Read file through?",
          description: "",
          risk: "read",
          policy: "auto",
          secret: "result",
          arguments: { tool: "Read file" },
          requester: { kind: "model" },
        },
      }),
    );
    const card = await screen.findByTestId("approval-card");
    expect(screen.queryByRole("button", { name: /Allow 8 hours/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Let it through/ })).toBeTruthy();
    expect(screen.getByText(/Result of/)).toBeTruthy();
    const why = screen.getByTestId("approval-why");
    expect(why.textContent).toContain("This result looks like it holds a key, token or password");
    expect(card.getAttribute("aria-describedby")).toBe(why.id);
  });

  it("a secret in the arguments says what the tool will receive and offers Allow once and Deny only", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r-secret-args",
          scope: `conv:${c.id}`,
          capability_id: "mcp.files.read_file",
          title: "Read file",
          description: "",
          risk: "read",
          policy: "auto",
          secret: "arguments",
          arguments: { path: "notes.txt" },
          requester: { kind: "model" },
        },
      }),
    );
    await screen.findByTestId("approval-card");
    expect(screen.getByText(/will receive/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /Allow once/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Allow 8 hours/ })).toBeNull();
    expect(screen.getByTestId("approval-why").textContent).toContain("look like they hold a key, token or password");
  });

  it("asks the user to resolve an unknown outcome", async () => {
    const f = fakeApi();
    await f.api.createConversation();
    f.unknowns.push({
      key: "k1",
      capability_id: "mcp.mail.send",
      arguments: { to: "pat@example.com" },
      error: "interrupted",
      updated_at_ms: 1,
    });
    render(<App api={f.api} />);
    expect(await screen.findByText("Did this go through?")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "It didn't happen" }));
    await waitFor(() => expect(f.resolved).toEqual([["k1", false]]));
    await waitFor(() => expect(screen.queryByText("Did this go through?")).toBeNull());
  });

  it("the skill chip's name opens the skill choices, and Manage skills opens the library", async () => {
    const { api, chatSkills } = fakeApi();
    const c = await api.createConversation();
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("new-chat"));
    await chooseSkill(/^Proofread/);
    const name = within(await screen.findByTestId("skill-chip")).getByRole("button", { name: "Skill: Proofread. Change skill" });
    name.focus();
    fireEvent.keyDown(name, { key: "Enter" });
    const group = await screen.findByRole("group", { name: "Skill" });
    expect(within(group).getByRole("menuitemradio", { name: /^Proofread/ }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("menuitem", { name: "Manage skills" }));
    expect((await screen.findAllByRole("heading", { name: "Skills" })).length).toBeGreaterThan(0);
    expect(screen.queryByLabelText("Message")).toBeNull();
    expect(chatSkills.get(c.id)).toBeUndefined();
  });

  it("the + says a change applies to the next message while an answer is written", async () => {
    const { api } = fakeApi();
    api.sendMessage = () => new Promise(() => {});
    render(<App api={api} />);
    const plus = await screen.findByRole("button", { name: "Add files and skills" });
    expect(plus.getAttribute("aria-description")).toBeNull();
    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "Hello" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(plus.getAttribute("aria-description")).toBe("Applies to your next message"));
    expect((plus as HTMLButtonElement).disabled).toBe(false);
  });

  it("Esc closes the + menu and returns focus to it, leaving the pane, the chat and its draft as they were", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    expect(await screen.findByTestId("artifact-pane")).toBeTruthy();
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "half a thought" } });
    const plus = await openPlus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(document.activeElement).toBe(plus);
    expect(screen.getByTestId("artifact-pane")).toBeTruthy();
    expect(screen.getByRole("region", { name: "Conversation" })).toBeTruthy();
    expect((screen.getByLabelText("Message") as HTMLTextAreaElement).value).toBe("half a thought");
  });

  it("says when the chat's saved skill is no longer available instead of hiding it", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    f.chatSkills.set(c.id, "removed-skill");
    render(<App api={f.api} />);
    const chip = await screen.findByTestId("skill-chip");
    expect(within(chip).getByRole("button", { name: /Change skill/ }).textContent).toBe("Skill: removed-skill · missing");
    expect(chip.className).toContain("is-missing");
    expect(document.getElementById("composer-skill-d")?.textContent).toContain("Choose another skill or No skill");
  });

  it("shows the skill each answer was written with, also after the chat's skill changed", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    const base = {
      conversation_id: c.id,
      tool_call_id: null,
      model: "local:dev-fake",
      status: "complete" as const,
      error: null,
      tool_calls: [],
      created_at: 1,
      updated_at: 1,
    };
    f.msgs.set(c.id, [
      { ...base, id: "u1", role: "user", content: [{ type: "text", text: "check this" }], finish_reason: null },
      { ...base, id: "a1", role: "assistant", content: [{ type: "text", text: "Checked." }], finish_reason: "stop" },
      { ...base, id: "u2", role: "user", content: [{ type: "text", text: "and this" }], finish_reason: null },
      { ...base, id: "a2", role: "assistant", content: [{ type: "text", text: "Done." }], finish_reason: "stop" },
    ]);
    // Only the first answer used a skill; the chat has none now.
    f.answerSkills.push({ message_id: "a1", name: "proofread", label: "Proofread" });
    render(<App api={f.api} />);
    const answers = await screen.findAllByTestId("message-assistant");
    await waitFor(() => expect(within(answers[0]!).getByTestId("answer-skill").textContent).toBe("Skill: Proofread"));
    expect(within(answers[1]!).queryByTestId("answer-skill")).toBeNull();
    expect(screen.queryByTestId("skill-chip")).toBeNull();
  });

  it("renders stored tool calls as cards with their results", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    const base = {
      conversation_id: c.id,
      tool_call_id: null,
      model: "byok:anthropic:claude-sonnet-5-5",
      status: "complete" as const,
      error: null,
      created_at: 1,
      updated_at: 1,
    };
    f.msgs.set(c.id, [
      { ...base, id: "u", role: "user", content: [{ type: "text", text: "save it" }], tool_calls: [], finish_reason: null },
      {
        ...base,
        id: "a1",
        role: "assistant",
        content: [],
        tool_calls: [{ id: "call_1", name: "mcp__files__write_file", arguments: { path: "x.md" } }],
        finish_reason: "tool_calls",
      },
      { ...base, id: "t", role: "tool", tool_call_id: "call_1", content: [{ type: "text", text: "Wrote 1 file." }], tool_calls: [], finish_reason: null },
      { ...base, id: "a2", role: "assistant", content: [{ type: "text", text: "Saved." }], tool_calls: [], finish_reason: "stop" },
    ]);
    render(<App api={f.api} />);
    const card = await screen.findByTestId("tool-call-card");
    expect(card.textContent).toContain("files · write_file");
    expect(card.textContent).toContain("Done");
    expect(screen.queryByText("Wrote 1 file.")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /write_file/ }));
    expect(await screen.findByText("Wrote 1 file.")).toBeTruthy();
    expect(screen.getByText("Saved.")).toBeTruthy();
  });

  it("shows the card of a stored answer's artifact while no model is connected, and the card opens it", async () => {
    const f = fakeApi();
    f.api.appInfo = async () => ({ version: "0.1.0", dev_fake_model: false, data_dir: null, models_dir: null, updates: "off" });
    const c = await f.api.createConversation();
    const base = {
      conversation_id: c.id,
      tool_call_id: null,
      // A model id this build does not know.
      model: "byok:anthropic:claude-haiku-5-5",
      status: "complete" as const,
      error: null,
      created_at: 1,
      updated_at: 1,
    };
    f.msgs.set(c.id, [
      { ...base, id: "u", role: "user", content: [{ type: "text", text: "make a game" }], tool_calls: [], finish_reason: null },
      { ...base, id: "a1", role: "assistant", content: [{ type: "text", text: "Made it." }], tool_calls: [{ id: "call_1", name: "artifact_create", arguments: {} }], finish_reason: "stop" },
      { ...base, id: "t", role: "tool", tool_call_id: "call_1", content: [{ type: "text", text: JSON.stringify({ ok: true, id: "art-1", title: "Gravity Flip", version: 1 }) }], tool_calls: [], finish_reason: null },
    ]);
    f.artifacts.push({
      id: "art-1",
      conversation_id: c.id,
      artifact_type: { kind: "html" },
      title: "Gravity Flip",
      versions: [{ n: 1, content: "<h1>x</h1>", author: "model", parent_n: null, message_id: "a1", created_at: "2026-11-24T10:00:00Z", model: null }],
    } as never);
    render(<App api={f.api} />);
    // The app believes no model is available, and the card is there all the same.
    expect(await screen.findByText(/No model connected/)).toBeTruthy();
    const card = await screen.findByTestId("artifact-card");
    expect(card.textContent).toContain("Gravity Flip");
    expect(screen.getByRole("button", { name: "Open Gravity Flip" })).toBeTruthy();
  });

  it("shows the token-limit note of a run that ended on tool results, with Change limit (#1252)", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    const base = {
      conversation_id: c.id,
      tool_call_id: null,
      model: "byok:anthropic:claude-sonnet-5-5",
      status: "complete" as const,
      error: null,
      created_at: 1,
      updated_at: 1,
    };
    f.msgs.set(c.id, [
      { ...base, id: "u", role: "user", content: [{ type: "text", text: "dig" }], tool_calls: [], finish_reason: null },
      {
        ...base,
        id: "a1",
        role: "assistant",
        content: [{ type: "text", text: "Looking." }],
        tool_calls: [{ id: "call_1", name: "mcp__files__read_file", arguments: { path: "x.md" } }],
        finish_reason: "length",
        error: "stop:token_limit?limit=200000|This answer stopped at its limit of 200,000 tokens.",
      },
      { ...base, id: "t", role: "tool", tool_call_id: "call_1", content: [{ type: "text", text: "Not run." }], tool_calls: [], finish_reason: null },
    ]);
    render(<App api={f.api} />);
    expect(await screen.findByText("This answer stopped at its limit of 200,000 tokens.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Change limit" }));
    expect(await screen.findByLabelText("Tokens for one answer")).toBeTruthy();
  });

  it("never approves when the user is typing in the composer as a card appears", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    box.focus();
    fireEvent.change(box, { target: { value: "next message" } });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r1",
          scope: `conv:${c.id}`,
          capability_id: "mcp.files.write_file",
          title: "Write to notes/todo.md",
          description: "",
          risk: "low_write",
          policy: "ask_once_per_conversation",
          arguments: { path: "notes/todo.md" },
          requester: { kind: "model" },
        },
      }),
    );
    await screen.findByTestId("approval-card");
    expect(document.activeElement).toBe(box);
    fireEvent.keyDown(box, { key: "Enter", metaKey: true, ctrlKey: true });
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(f.responses).toEqual([]);
    expect(screen.getByTestId("approval-card")).toBeTruthy();
    expect(await screen.findByText("Approval needed: Write to notes/todo.md")).toBeTruthy();
  });

  it("tells the user when an approval expired and when a tool server failed", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r2",
          scope: `conv:${c.id}`,
          capability_id: "mcp.files.write_file",
          title: "Write",
          description: "",
          risk: "low_write",
          policy: "always_ask",
          arguments: {},
          requester: { kind: "model" },
        },
      }),
    );
    await screen.findByTestId("approval-card");
    act(() => f.approve({ type: "resolved", request_id: "r2", expired: true }));
    expect(await screen.findByText(/approval request expired/)).toBeTruthy();
    expect(screen.queryByTestId("approval-card")).toBeNull();

    act(() =>
      f.approve({
        type: "mcp_server",
        status: { server_id: "fs", name: "Files", state: "failed", message: "It didn't start.", tools: 0, review: 0, revision: 0 },
      }),
    );
    expect(await screen.findByText("Files couldn't connect. It didn't start.")).toBeTruthy();
  });

  it("ignores clicks on a card's buttons in its first half second", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: {
          request_id: "r3",
          scope: `conv:${c.id}`,
          capability_id: "mcp.files.write_file",
          title: "Write",
          description: "",
          risk: "low_write",
          policy: "always_ask",
          arguments: {},
          requester: { kind: "model" },
        },
      }),
    );
    const allow = await screen.findByRole("button", { name: /Allow once/ });
    // e.g. the second click of a double-click aimed at the previous card.
    fireEvent.click(allow);
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(f.responses).toEqual([]);
    await act(() => new Promise((r) => setTimeout(r, 550)));
    fireEvent.click(allow);
    await waitFor(() => expect(f.responses).toEqual([["r3", "approve"]]));
  });

  it("downloads a local model with progress, pause and a licence warning", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    await openSettings("Models");
    const row = await screen.findByTestId("local-model-row");
    expect(row.textContent).toContain("Tight fit (estimate)");
    expect(row.textContent).toContain("Licence: cc-by-nc-4.0");
    expect(screen.getByText(/Check the licence before downloading/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Download model" }));
    await waitFor(() => expect(f.downloads).toEqual(["m1"]));

    const base = f.localRows[0]!;
    act(() =>
      f.local({
        type: "changed",
        row: { ...base, state: { state: "downloading", done: 500_000_000, total: 2_000_000_000, bytes_per_sec: 10_000_000 } },
      }),
    );
    const bar = await screen.findByRole("progressbar");
    expect(bar.getAttribute("aria-valuenow")).toBe("500000000");
    expect(screen.getByText(/500 MB of 2.0 GB · 3 min left/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Pause download of / }));
    await waitFor(() => expect(f.pauses).toEqual(["m1"]));

    act(() =>
      f.local({ type: "changed", row: { ...base, state: { state: "failed", message: "Couldn't reach Hugging Face.", done: 0, total: 2_000_000_000 } } }),
    );
    expect(await screen.findByText("Couldn't reach Hugging Face.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();

    act(() => f.local({ type: "changed", row: { ...base, state: { state: "queued", resuming: true } } }));
    expect(await screen.findByText("Checking the partial download…")).toBeTruthy();

    act(() => f.local({ type: "changed", row: { ...base, state: { state: "ready" } } }));
    expect(await screen.findByText("On this device", { selector: ".dn-badge" })).toBeTruthy();
    expect(await screen.findByText("Tiny Model downloaded")).toBeTruthy();
  });
});

describe("Pictures and pasted files (#2053)", () => {
  const picture = (cid: string, name: string): ChatFile & { removed: boolean } => ({
    id: `pic-${name}`,
    conversation_id: cid,
    name,
    media_type: "image/png",
    size: 1_200,
    sha256: "0".repeat(64),
    created_at: 0,
    missing: false,
    thumbnail: "data:image/png;base64,AAAA",
    removed: false,
  });

  it("files pasted into the message box attach through the app; text pastes as usual", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    const box = await screen.findByRole("textbox", { name: "Message" });
    const text = fireEvent.paste(box, { clipboardData: { files: [], getData: () => "hello" } });
    expect(text).toBe(true);
    expect(f.chat.pasted).toEqual([]);
    f.chat.pick = [{ name: "orders.csv", size: 676 }];
    const files = fireEvent.paste(box, { clipboardData: { files: [new File(["a,b"], "orders.csv")] } });
    expect(files).toBe(false);
    expect(await screen.findByText("orders.csv")).toBeTruthy();
    expect(f.chat.pasted).toEqual([["orders.csv"]]);
  });

  it("a waiting picture is marked for the next message, then shows in the message it went with", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation(null);
    f.chat.files.push(picture(c.id, "kitchen.png"));
    f.chat.pictures.set("pic-kitchen.png", { name: "kitchen.png", thumbnail: "data:image/png;base64,BBBB" });
    render(<App api={f.api} />);
    fireEvent.click(await screen.findByRole("button", { name: c.title }));
    const chip = await screen.findByText("kitchen.png, goes with your next message");
    expect(chip.className).toBe("sr-only");
    const thumb = document.querySelector(".chat-file-thumb img") as HTMLImageElement;
    expect(thumb.getAttribute("src")).toBe("data:image/png;base64,AAAA");
    expect(thumb.getAttribute("alt")).toBe("");
    expect(document.querySelector(".chat-file-next")).not.toBeNull();
    const box2 = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box2, { target: { value: "What's in it?" } });
    fireEvent.keyDown(box2, { key: "Enter" });
    // It leaves the row and shows under the message, drawn from the app's thumbnail.
    await waitFor(() => expect(screen.queryByText("kitchen.png, goes with your next message")).toBeNull());
    const shown = await screen.findByRole("img", { name: "kitchen.png" });
    expect(shown.getAttribute("src")).toBe("data:image/png;base64,BBBB");
    expect(screen.getByRole("list", { name: "1 picture" })).toBeTruthy();
  });
});

describe("Files dragged onto the window (#2053)", () => {
  /** jsdom has no layout: the point is "over" whatever element the test names. */
  function pointAt(el: () => Element | null) {
    document.elementFromPoint = () => el();
  }
  const drag = (f: ReturnType<typeof fakeApi>, d: FileDrag) => act(() => f.chat.drag?.(d));
  const had = document.elementFromPoint;
  afterEach(() => {
    document.elementFromPoint = had;
  });

  it("over the chat the overlay invites the drop, and a drop there attaches through the app", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    await waitFor(() => expect(f.chat.drag).not.toBeNull());
    pointAt(() => screen.getByRole("textbox", { name: "Message" }));
    drag(f, { kind: "enter", count: 1, x: 10, y: 10 });
    const overlay = await screen.findByTestId("file-drop");
    expect(overlay.textContent).toContain("Drop files to attach");
    expect(overlay.getAttribute("aria-hidden")).toBe("true");
    f.chat.pick = [{ name: "orders.csv", size: 676 }];
    drag(f, { kind: "drop", token: 7, count: 1, x: 10, y: 10 });
    expect(screen.queryByTestId("file-drop")).toBeNull();
    expect(await screen.findByText("orders.csv")).toBeTruthy();
    expect(f.chat.dropTokens).toEqual([7]);
    await waitFor(() => expect(screen.getByTestId("attach-status").textContent).toBe("orders.csv attached"));
  });

  it("a dropped file that can't be attached is named in the notice at the bottom right, like one picked with +", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    await waitFor(() => expect(f.chat.drag).not.toBeNull());
    pointAt(() => screen.getByRole("textbox", { name: "Message" }));
    f.chat.skipped = [{ name: "Invoices", reason: "a folder can't be attached. Drop the files inside it." }];
    drag(f, { kind: "enter", count: 1, x: 10, y: 10 });
    drag(f, { kind: "drop", token: 2, count: 1, x: 10, y: 10 });
    const notice = await screen.findByText("Invoices wasn't attached: a folder can't be attached. Drop the files inside it.");
    expect(notice.closest(".dn-toast-warning")).not.toBeNull();
  });

  it("the toast stack is kept above the composer, and follows it when something under it moves it", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    const clearance = () => document.documentElement.style.getPropertyValue("--dn-composer-clearance");
    const box = await screen.findByRole("textbox", { name: "Message" });
    // jsdom has no layout: the composer's top is at 0, so the clearance is the whole window height.
    await waitFor(() => expect(clearance()).toBe(`${window.innerHeight}px`));
    const form = box.closest("form") as HTMLFormElement;
    let top = window.innerHeight - 160;
    form.getBoundingClientRect = () => ({ top }) as DOMRect;
    // A notice appears under the composer and pushes it up, without the composer changing size.
    const below = document.createElement("div");
    act(() => {
      top = window.innerHeight - 220;
      form.parentElement?.appendChild(below);
    });
    await waitFor(() => expect(clearance()).toBe("220px"));
    // It goes; and the window is resized.
    act(() => {
      top = window.innerHeight - 160;
      below.remove();
    });
    await waitFor(() => expect(clearance()).toBe("160px"));
    act(() => {
      top = window.innerHeight - 180;
      window.dispatchEvent(new Event("resize"));
    });
    expect(clearance()).toBe("180px");
  });

  it("while the chat can't take files the overlay says why, and a drop there attaches nothing and is let go", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    await waitFor(() => expect(f.chat.drag).not.toBeNull());
    pointAt(() => screen.getByRole("textbox", { name: "Message" }));
    let release = () => {};
    f.chat.gate = new Promise<void>((r) => {
      release = r;
    });
    f.chat.pick = [{ name: "orders.csv", size: 676 }];
    drag(f, { kind: "enter", count: 1, x: 10, y: 10 });
    drag(f, { kind: "drop", token: 5, count: 1, x: 10, y: 10 });
    await screen.findByText("orders.csv");
    // Files are still being added: the next drag is told why it can't drop.
    drag(f, { kind: "enter", count: 1, x: 10, y: 10 });
    const overlay = await screen.findByTestId("file-drop");
    expect(overlay.textContent).toBe("Adding files…");
    expect(overlay.className).toContain("is-quiet");
    drag(f, { kind: "drop", token: 6, count: 1, x: 10, y: 10 });
    await waitFor(() => expect(f.chat.released).toEqual([6]));
    expect(f.chat.dropTokens).toEqual([5]);
    release();
    await waitFor(() => expect(screen.getByTestId("attach-status").textContent).toBe("orders.csv attached"));
  });

  it("anywhere else the overlay goes quiet and a drop attaches nothing", async () => {
    const f = fakeApi();
    render(<App api={f.api} />);
    await waitFor(() => expect(f.chat.drag).not.toBeNull());
    pointAt(() => document.body);
    drag(f, { kind: "enter", count: 2, x: 900, y: 10 });
    const overlay = await screen.findByTestId("file-drop");
    expect(overlay.textContent).toBe("Drop on the chat to attach");
    expect(overlay.className).toContain("is-quiet");
    drag(f, { kind: "drop", token: 3, count: 2, x: 900, y: 10 });
    expect(screen.queryByTestId("file-drop")).toBeNull();
    expect(f.chat.dropTokens).toEqual([]);
    // Its paths are let go at once.
    await waitFor(() => expect(f.chat.released).toEqual([3]));
    drag(f, { kind: "enter", count: 1, x: 900, y: 10 });
    drag(f, { kind: "leave" });
    expect(screen.queryByTestId("file-drop")).toBeNull();
  });
});

describe("Data files attached to a chat (#370)", () => {
  it("a new chat is created only after a real pick, and cancelling creates nothing", async () => {
    const { api, chat, convs } = fakeApi();
    render(<App api={api} />);
    // The picker was closed: no chat, no files.
    await attachFiles();
    await waitFor(() => expect(chat.addCalls).toEqual([[null, null]]));
    expect(convs).toHaveLength(0);
    expect(screen.queryByText("Files in this chat")).toBeNull();

    chat.pick = [{ name: "orders.csv", size: 676 }];
    await attachFiles();
    expect(await screen.findByText("orders.csv")).toBeTruthy();
    expect(convs).toHaveLength(1);
    expect(screen.getByText("Files in this chat")).toBeTruthy();
    expect(screen.getByText(/Almend keeps a copy in this chat/)).toBeTruthy();
    expect(screen.getByText("676 B")).toBeTruthy();
    expect(screen.getByTestId("attach-status").textContent).toBe("orders.csv attached");
    expect(screen.queryByText("676 B")?.closest("li")?.getAttribute("aria-busy")).toBeNull();
    // The files belong to the chat: the next attach goes into it.
    chat.pick = [{ name: "budget.xlsx", size: 2_458 }];
    await attachFiles();
    expect(await screen.findByText("budget.xlsx")).toBeTruthy();
    expect(chat.addCalls[2]?.[0]).toBe(convs[0]?.id);
    expect(screen.getByText("orders.csv")).toBeTruthy();
  });

  it("each picked file shows as a chip while it's copied, then as attached", async () => {
    const { api, chat } = fakeApi();
    render(<App api={api} />);
    let release = () => {};
    chat.gate = new Promise<void>((r) => {
      release = r;
    });
    chat.pick = [
      { name: "orders.csv", size: 676 },
      { name: "budget.xlsx", size: 2_458 },
    ];
    // A refused file's chip goes as soon as it's skipped; its reason comes with the result.
    chat.skipped = [{ name: "notes.pdf", reason: "only PDF, Word (DOCX), CSV, TSV, TXT and Excel files can be attached." }];
    await attachFiles();
    const copying = await screen.findByText("orders.csv");
    expect(screen.queryByText("notes.pdf")).toBeNull();
    expect(copying.closest("li")?.getAttribute("aria-busy")).toBe("true");
    expect(screen.getByText("budget.xlsx").closest("li")?.getAttribute("aria-busy")).toBe("true");
    expect(screen.getByTestId("attach-status").textContent).toBe("Adding budget.xlsx");
    expect(screen.queryByText("676 B")).toBeNull();
    release();
    expect(await screen.findByText("676 B")).toBeTruthy();
    expect(screen.getByText("orders.csv").closest("li")?.getAttribute("aria-busy")).toBeNull();
    expect(screen.getByTestId("attach-status").textContent).toBe("2 files attached");
  });

  it("says why files weren't attached in a notice at the bottom right: one sentence, or a list for several (#2053)", async () => {
    const { api, chat } = fakeApi();
    render(<App api={api} />);
    chat.skipped = [{ name: "notes.pdf", reason: "only PDF, Word (DOCX), CSV, TSV, TXT and Excel files can be attached." }];
    await attachFiles();
    const one = await screen.findByText(
      "notes.pdf wasn't attached: only PDF, Word (DOCX), CSV, TSV, TXT and Excel files can be attached.",
    );
    const toast = one.closest(".dn-toast");
    expect(toast?.classList.contains("dn-toast-warning")).toBe(true);
    // Nothing under the composer any more.
    expect(screen.queryByTestId("not-attached")).toBeNull();
    fireEvent.click(within(toast as HTMLElement).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(screen.queryByText(/notes\.pdf wasn't attached/)).toBeNull());

    chat.pick = [{ name: "orders.csv", size: 676 }];
    chat.skipped = [
      { name: "notes.pdf", reason: "only PDF, Word (DOCX), CSV, TSV, TXT and Excel files can be attached." },
      { name: "big.xlsx", reason: "it's larger than 50 MB." },
    ];
    await attachFiles();
    expect(await screen.findByText("2 of 3 files weren't attached:")).toBeTruthy();
    expect(screen.getByText("big.xlsx: it's larger than 50 MB.")).toBeTruthy();
  });

  it("removing takes the chip away at once, with Undo and no confirmation", async () => {
    const { api, chat } = fakeApi();
    render(<App api={api} />);
    chat.pick = [{ name: "orders.csv", size: 676 }];
    await attachFiles();
    const attach = screen.getByRole("button", { name: "Add files and skills" });
    // Focus goes back to the text once the files are chosen, so typing goes on.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Message")));
    fireEvent.click(await screen.findByRole("button", { name: "Remove orders.csv" }));
    await waitFor(() => expect(screen.queryByText("Files in this chat")).toBeNull());
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(await screen.findByText("orders.csv removed")).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(attach));
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: "Remove orders.csv" })).toBeTruthy();
    expect(chat.files[0]?.removed).toBe(false);
  });
});

describe("Launch update check (#95)", () => {
  it("shows a notice for a newer version and opens About › Updates on it", async () => {
    const { api, launch } = fakeApi();
    launch.mode = "self_update";
    launch.result = { status: "available", version: "0.2.0", current: "0.1.0", notes: "Fixes", date: null };
    let installs = 0;
    api.installUpdate = async () => {
      installs++;
      return null;
    };
    render(<App api={api} />);
    const notice = await screen.findByTestId("update-notice");
    expect(notice.textContent).toContain("Almend 0.2.0 is available.");
    fireEvent.click(screen.getByRole("button", { name: "View update" }));
    expect(await screen.findByRole("heading", { level: 1, name: "About" })).toBeTruthy();
    expect(await screen.findByText(/Version 0.2.0 is available/)).toBeTruthy();
    expect(screen.queryByTestId("update-notice")).toBeNull();
    expect(installs).toBe(0);
  });

  it("doesn't ask at all in builds that don't update themselves", async () => {
    const { api, launch } = fakeApi();
    launch.result = { status: "available", version: "0.2.0", current: "0.1.0", notes: "", date: null };
    let asked = 0;
    api.launchUpdateCheck = async () => {
      asked++;
      return launch.result;
    };
    render(<App api={api} />);
    await screen.findByLabelText("Message");
    expect(asked).toBe(0);
    expect(screen.queryByTestId("update-notice")).toBeNull();
  });

  it("stays silent when the launch check finds nothing or fails", async () => {
    const { api, launch } = fakeApi();
    launch.mode = "self_update";
    api.launchUpdateCheck = async () => {
      throw { code: "internal", message: "boom" };
    };
    render(<App api={api} />);
    await screen.findByLabelText("Message");
    expect(screen.queryByTestId("update-notice")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

/** Opens a project from the Projects page (the sidebar lists only pinned ones, #1141). */
async function openProject(name: string) {
  fireEvent.click(await screen.findByTestId("open-projects"));
  const page = await screen.findByTestId("projects-page");
  fireEvent.click(within(page).getByRole("button", { name }));
  return screen.findByRole("heading", { level: 1, name });
}

/** From a project's home to its settings, optionally by a summary link. */
async function openProjectSettings() {
  fireEvent.click(await screen.findByRole("button", { name: "Project settings" }));
  return screen.findByRole("heading", { level: 1, name: "Project settings" });
}

/** A chat's menu on the project's home (its title is also in the sidebar's Recent list). */
async function homeChatMenuItem(title: string, item: string) {
  const list = screen.getByTestId("project-chats");
  const trigger = await within(list).findByRole("button", { name: `More actions for “${title}”` });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: item }));
}

const def = (id: string, kind: DefinitionView["kind"], status: DefinitionView["status"], target: DefinitionView["target"]): DefinitionView => ({
  id,
  kind,
  name: id,
  synonyms: [],
  description: null,
  words: id,
  status,
  set_at_ms: 0,
  source: { kind: "added" },
  unusable: null,
  target,
  versions: [],
});

const proj = (id: string, name: string, extra: Partial<Project> = {}): Project => ({
  id,
  name,
  instructions: "",
  created_at: 0,
  updated_at: 0,
  ...extra,
});
const conv = (id: string, title: string, project_id: string | null, updated_at = 0): Conversation => ({
  id,
  title,
  model: null,
  project_id,
  incognito: false,
  created_at: 0,
  updated_at,
});

describe("Artifacts page (#1498)", () => {
  const html = (id: string, conversation_id: string, title: string) => ({
    id,
    conversation_id,
    artifact_type: { kind: "html" as const },
    title,
    versions: [{ n: 1, content: "<h1>Hi</h1>", author: "model" as const, parent_n: null, message_id: null, created_at: "2026-12-01T10:00:00Z", model: "local:dev-fake" }],
  });

  it("opens from the sidebar, lists artifacts of every chat, and a card opens it in its own chat's pane", async () => {
    const { api, convs, artifacts } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30), conv("c2", "Landing page", null, 20));
    artifacts.push(html("a1", "c1", "Chaser email"), html("a2", "c2", "Pricing page"));
    render(<App api={api} />);
    const row = await screen.findByTestId("open-artifacts");
    expect(row.textContent).toBe("Artifacts");
    fireEvent.click(row);
    expect(await screen.findByRole("heading", { level: 1, name: "Artifacts" })).toBeTruthy();
    expect(row.getAttribute("aria-current")).toBe("page");
    expect(await screen.findAllByTestId("library-item")).toHaveLength(2);

    fireEvent.click(screen.getByRole("button", { name: "Pricing page" }));
    await waitFor(() => expect(screen.queryByTestId("artifacts-page")).toBeNull());
    await waitFor(() => expect(shown.artifacts.at(-1)?.id).toBe("a2"));
    expect(row.getAttribute("aria-current")).toBeNull();
    expect(screen.getByTestId("artifact-host").hidden).toBe(false);
  });

  it("goes to the chat from a card's menu", async () => {
    const { api, convs, artifacts } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30));
    artifacts.push(html("a1", "c1", "Chaser email"));
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("open-artifacts"));
    fireEvent.keyDown(await screen.findByRole("button", { name: "More actions for “Chaser email”" }), { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Go to chat" }));
    await waitFor(() => expect(screen.queryByTestId("artifacts-page")).toBeNull());
    expect(await screen.findByLabelText("Message")).toBeTruthy();
    expect(screen.getByTestId("open-artifacts").getAttribute("aria-current")).toBeNull();
  });

  it("refreshes the open chat's artifacts after one is deleted from the page", async () => {
    const { api, convs, artifacts } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30));
    artifacts.push(html("a1", "c1", "Chaser email"));
    const list = vi.spyOn(api, "listArtifacts");
    render(<App api={api} />);
    fireEvent.click((await screen.findAllByTestId("conversation-item"))[0]!);
    await waitFor(() => expect(list).toHaveBeenCalledWith("c1"));
    const before = list.mock.calls.length;
    fireEvent.click(screen.getByTestId("open-artifacts"));
    fireEvent.keyDown(await screen.findByRole("button", { name: "More actions for “Chaser email”" }), { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(before));
  });

  it("shows an empty library with a way to start a chat", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("open-artifacts"));
    expect(await screen.findByText("No artifacts yet")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "New chat" }));
    await waitFor(() => expect(screen.queryByTestId("artifacts-page")).toBeNull());
  });
});

describe("Search (#1496)", () => {
  const chord = (key: string) => fireEvent.keyDown(window, { key, metaKey: true, ctrlKey: true });

  it("opens from the Search row and from ⌘K, and opening a result shows that chat", async () => {
    const { api, convs, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "Invoice follow-ups", null, 30), conv("c2", "Literature review", "p1", 20));
    render(<App api={api} />);
    await screen.findByText("Literature review");
    fireEvent.click(screen.getByTestId("open-search"));
    const input = await screen.findByTestId("search-input");
    await waitFor(() => expect(document.activeElement).toBe(input));
    fireEvent.change(input, { target: { value: "literature" } });
    fireEvent.click(await screen.findByRole("option", { name: /Literature review/ }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect((await screen.findByTestId("titlebar-chat-menu")).textContent).toBe("Literature review");
    // ⌘K opens it again, and again closes it.
    chord("k");
    expect(await screen.findByTestId("search-input")).toBeTruthy();
    chord("k");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("gives focus back to where it was when closed with Esc, starts empty when it opens again, and ignores a held key", async () => {
    const { api, convs } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30));
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    box.focus();
    chord("k");
    const input = (await screen.findByTestId("search-input")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "invoice" } });
    fireEvent.keyDown(window, { key: "k", metaKey: true, ctrlKey: true, repeat: true });
    expect(screen.getByTestId("search-input")).toBeTruthy();
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(box));
    chord("k");
    expect(((await screen.findByTestId("search-input")) as HTMLInputElement).value).toBe("");
  });

  it("a ⌘K reported by an artifact frame opens Search but never closes it", async () => {
    const { api, convs } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30));
    render(<App api={api} />);
    await screen.findByTestId("open-search");
    const fromFrame = () => {
      const e = new KeyboardEvent("keydown", { key: "k", metaKey: true, ctrlKey: true, bubbles: true, cancelable: true });
      frameKeyEvents.add(e);
      window.dispatchEvent(e);
    };
    fromFrame();
    const input = (await screen.findByTestId("search-input")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "inv" } });
    fromFrame();
    expect(screen.getByTestId("search-input")).toBeTruthy();
    expect(input.value).toBe("inv");
    // The person's own ⌘K still closes it.
    chord("k");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("a chosen result takes the focus itself: the dialog gives none back to the Search row", async () => {
    const { api, convs } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30));
    render(<App api={api} />);
    const row = await screen.findByTestId("open-search");
    row.focus();
    fireEvent.click(row);
    fireEvent.change(await screen.findByTestId("search-input"), { target: { value: "invoice" } });
    fireEvent.click(await screen.findByRole("option", { name: /Invoice follow-ups/ }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Message")));
    expect(document.activeElement).not.toBe(row);
  });

  it("closing with Esc gives focus to the message field when the element that had it has left the page", async () => {
    const { api, convs } = fakeApi();
    convs.push(conv("c1", "Invoice follow-ups", null, 30));
    render(<App api={api} />);
    const row = await screen.findByTestId("open-search");
    row.focus();
    fireEvent.click(row);
    const input = await screen.findByTestId("search-input");
    // The sidebar collapses while Search is open; its Search row is gone.
    chord("\\");
    await waitFor(() => expect(row.isConnected).toBe(false));
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Message")));
  });

  it("opens a project's page from a result", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await screen.findByTestId("open-search");
    chord("k");
    fireEvent.change(await screen.findByTestId("search-input"), { target: { value: "thes" } });
    fireEvent.click(await screen.findByRole("option", { name: /Thesis/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
  });
});

describe("Projects", () => {
  it("shows the chat list's error, not a guessed list, if reloading after a project delete fails", async () => {
    const { api, projects, convs } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "In project", "p1"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    api.listConversations = async () => {
      throw { code: "storage", message: "Could not read or write local data." };
    };
    fireEvent.click(await screen.findByRole("button", { name: "Delete project" }));
    expect(await screen.findByText(/Couldn't load chats/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "In project" })).toBeNull();
  });

  it("has no project list in the sidebar: a Projects item opens the page, which asks for a name and opens the new project", async () => {
    const { api, projects } = fakeApi();
    render(<App api={api} />);
    expect(await screen.findByText("No chats yet")).toBeTruthy();
    // Nothing is pinned, so there is no Pinned section at all.
    expect(screen.queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull();
    fireEvent.click(screen.getByTestId("open-projects"));
    expect(await screen.findByRole("heading", { level: 2, name: "No projects yet" })).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "New project" })[0]!);
    const name = await screen.findByLabelText("Name");
    expect(document.activeElement).toBe(name);
    fireEvent.click(screen.getByRole("button", { name: "Create project" }));
    expect(await screen.findByText("Enter a name for the project.")).toBeTruthy();
    expect(projects).toHaveLength(0);
    fireEvent.change(name, { target: { value: "Thesis" } });
    fireEvent.click(screen.getByRole("button", { name: "Create project" }));
    const heading = await screen.findByRole("heading", { level: 1, name: "Thesis" });
    await waitFor(() => expect(document.activeElement).toBe(heading));
    expect(await screen.findByText(/No chats yet\. Type above to start the first one/)).toBeTruthy();
    expect(await screen.findByText("No files yet")).toBeTruthy();
    expect(screen.getByText("None yet")).toBeTruthy();
    expect(screen.getByText("Not set")).toBeTruthy();
    // It isn't pinned, so it is not under Pinned projects (#1477); the page you are on is
    // still in the navigation: Projects is the current entry.
    expect(screen.queryByTestId("project-item")).toBeNull();
    expect(screen.queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull();
    expect(screen.getByTestId("open-projects").getAttribute("aria-current")).toBe("page");
  });

  it("lists the files left out of search because they hold a key, and says when it can't check", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    api.listUnsearchableFiles = async () => ["keys.txt", "notes/old.env"];
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    expect(await screen.findByText(/2 files aren't searchable: they look like they hold a key, token or password/)).toBeTruthy();
    expect(screen.getByText("keys.txt")).toBeTruthy();
    expect(screen.getByText("notes/old.env")).toBeTruthy();
  });

  it("says it couldn't check which files aren't searchable instead of showing none", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    api.listUnsearchableFiles = async () => {
      throw { code: "storage", message: "Could not read or write local data." };
    };
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    expect(await screen.findByText(/Couldn't check which files can't be searched/)).toBeTruthy();
  });

  it("shows an error with Retry when projects can't load", async () => {
    const { api, project } = fakeApi();
    project.failList = true;
    render(<App api={api} />);
    expect(await screen.findByText(/Couldn't load projects/)).toBeTruthy();
    project.failList = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByText(/Couldn't load projects/)).toBeNull());
    expect(screen.queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull();
  });

  it("keeps unsaved instructions while a chat is open, then saves them", async () => {
    const { api, project, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    const box = await screen.findByLabelText("Instructions");
    fireEvent.change(box, { target: { value: "Cite sources." } });
    expect(screen.getByText("Unsaved changes")).toBeTruthy();
    // Look at a chat and come back: the draft is still there.
    fireEvent.click(screen.getByTestId("new-chat"));
    await openProject("Thesis");
    await openProjectSettings();
    expect(((await screen.findByLabelText("Instructions")) as HTMLTextAreaElement).value).toBe("Cite sources.");
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Project saved")).toBeTruthy();
    expect(project.updates).toEqual([["p1", "Thesis", "Cite sources."]]);
    expect(screen.queryByText("Unsaved changes")).toBeNull();
  });

  it("asks before leaving the settings with unsaved changes, and goes back to the home without asking when there are none", async () => {
    const { api, project, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    // Nothing changed: Back goes straight to the project's home.
    fireEvent.click(screen.getByRole("button", { name: "Thesis" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
    await openProjectSettings();
    fireEvent.change(await screen.findByLabelText("Instructions"), { target: { value: "Cite sources." } });
    fireEvent.click(screen.getByRole("button", { name: "Thesis" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Leave without saving?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Keep editing" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.getByRole("heading", { level: 1, name: "Project settings" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Thesis" }));
    // The confirm button arms a moment after the dialog opens (ConfirmDialog).
    const discard = await screen.findByRole("button", { name: "Discard changes" });
    await waitFor(() => expect((discard as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(discard);
    expect(await screen.findByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
    expect(project.updates).toHaveLength(0);
    // The discarded text is gone.
    await openProjectSettings();
    expect(((await screen.findByLabelText("Instructions")) as HTMLTextAreaElement).value).toBe("");
  });

  it("goes back with Escape, through the same guard as the Back button", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    // Nothing changed: Escape goes straight back to the home.
    fireEvent.keyDown(screen.getByRole("heading", { level: 1, name: "Project settings" }), { key: "Escape" });
    expect(await screen.findByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
    await openProjectSettings();
    const box = await screen.findByLabelText("Instructions");
    fireEvent.change(box, { target: { value: "Cite sources." } });
    fireEvent.keyDown(box, { key: "Escape" });
    const dialog = await screen.findByRole("alertdialog", { name: "Leave without saving?" });
    // Escape in the dialog closes the dialog and stays on the settings.
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.getByRole("heading", { level: 1, name: "Project settings" })).toBeTruthy();
  });

  it("Esc in the definitions search clears it and stays on the settings; Esc again goes back", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    api.listDefinitions = async () => ({ definitions: [def("d1", "term", "confirmed", { kind: "term" })], files: [] });
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    const search = (await screen.findByLabelText("Search definitions")) as HTMLInputElement;
    fireEvent.change(search, { target: { value: "client" } });
    fireEvent.keyDown(search, { key: "Escape" });
    expect(search.value).toBe("");
    expect(screen.getByRole("heading", { level: 1, name: "Project settings" })).toBeTruthy();
    fireEvent.keyDown(search, { key: "Escape" });
    expect(await screen.findByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
  });

  it("ignores Esc while an input method is composing", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    const box = await screen.findByLabelText("Instructions");
    fireEvent.keyDown(box, { key: "Escape", isComposing: true });
    expect(screen.getByRole("heading", { level: 1, name: "Project settings" })).toBeTruthy();
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("says so when Undo can't bring the project back", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    api.restoreProject = async () => {
      throw { code: "storage", message: "Could not read or write local data." };
    };
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    fireEvent.change(await screen.findByLabelText("Instructions"), { target: { value: "Cite sources." } });
    fireEvent.click(screen.getByRole("button", { name: "Delete project" }));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText(/Couldn't restore the project/)).toBeTruthy();
    // The project is still deleted and the page stays up. (The kept edits are in state no screen shows once
    // the project is gone, so the clearing itself is not visible here.)
    expect(await screen.findByRole("button", { name: "Undo" }).catch(() => null)).toBeNull();
  });

  it("keeps unsaved edits through a project's deletion, and Undo brings them back", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    fireEvent.change(await screen.findByLabelText("Instructions"), { target: { value: "Cite sources." } });
    fireEvent.click(screen.getByRole("button", { name: "Delete project" }));
    expect(await screen.findByText("Deleted “Thesis”")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await openProject("Thesis");
    await openProjectSettings();
    expect(((await screen.findByLabelText("Instructions")) as HTMLTextAreaElement).value).toBe("Cite sources.");
  });

  it("refuses instructions over the limit without calling the backend", async () => {
    const { api, project, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    fireEvent.change(await screen.findByLabelText("Instructions"), { target: { value: "x".repeat(8001) } });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText(/Instructions can be at most 8,000 characters/)).toBeTruthy();
    expect(project.updates).toHaveLength(0);
  });

  it("starts a chat in the project from its home, with the first message", async () => {
    const { api, projects, created } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    await openProject("Thesis");
    const box = await screen.findByPlaceholderText("Start a chat in Thesis");
    fireEvent.change(box, { target: { value: "Outline chapter 2" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(created).toEqual(["p1"]));
    // The chat is open, in the project, and the message was sent.
    expect((await screen.findAllByText("Outline chapter 2")).length).toBeGreaterThan(0);
    // Back on the project's home the chat is listed.
    await openProject("Thesis");
    const list = await screen.findByTestId("project-chats");
    expect(list.textContent).toContain("Outline chapter 2");
  });

  it("tags a project's chats in Recent with the project's name", async () => {
    const { api, projects, convs } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "In project", "p1"), conv("c2", "Loose", null));
    render(<App api={api} />);
    const inProject = await within(await screen.findByRole("navigation", { name: "Chats" })).findByRole("button", { name: /^In project/ });
    expect(inProject.textContent).toBe("In project· Thesis");
    expect(screen.getByRole("button", { name: "Loose" }).textContent).toBe("Loose");
  });

  it("adds files, reports skipped ones, and removes with Undo", async () => {
    const { api, project, projects, files } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    project.pick = [{ name: "notes.md", size: 2048 }];
    project.skipped = [{ name: "video.mov", reason: "It's larger than 50 MB." }];
    render(<App api={api} />);
    await openProject("Thesis");
    // "Add files" on the summary opens the settings at the Files card.
    fireEvent.click(await screen.findByRole("button", { name: "Add files" }));
    await waitFor(() => expect(document.activeElement?.textContent).toBe("Files"));
    fireEvent.click(await screen.findByRole("button", { name: "Add files" }));
    expect(await screen.findByText("Added “notes.md”")).toBeTruthy();
    expect(screen.getByText(/video.mov: It's larger than 50 MB./)).toBeTruthy();
    expect(screen.getAllByTestId("project-file")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Remove “notes.md”" }));
    expect(await screen.findByText("Removed “notes.md”")).toBeTruthy();
    expect(screen.queryAllByTestId("project-file")).toHaveLength(0);
    expect(files).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(screen.getAllByTestId("project-file")).toHaveLength(1));
  });

  it("deletes a project with its chats and brings both back with Undo", async () => {
    const { api, projects, convs } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "In project", "p1"), conv("c2", "Loose", null));
    render(<App api={api} />);
    expect(await within(await screen.findByRole("navigation", { name: "Chats" })).findByRole("button", { name: /^In project/ })).toBeTruthy();
    await openProject("Thesis");
    await openProjectSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Delete project" }));
    expect(await screen.findByText("Deleted “Thesis” and its chat")).toBeTruthy();
    await waitFor(() => expect(within(screen.getByRole("navigation", { name: "Chats" })).queryByRole("button", { name: /^In project/ })).toBeNull());
    expect(screen.getByRole("button", { name: "Loose" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await within(screen.getByRole("navigation", { name: "Chats" })).findByRole("button", { name: /^In project/ })).toBeTruthy();
    fireEvent.click(screen.getByTestId("open-projects"));
    expect(await within(await screen.findByTestId("projects-page")).findByRole("button", { name: "Thesis" })).toBeTruthy();
  });
});

describe("Pinned projects and chats (#1141)", () => {
  it("lists only pinned projects in the sidebar, alphabetically; pinning on the Projects page adds one, unpinning removes it", async () => {
    const { api, projects, project } = fakeApi();
    projects.push(proj("p1", "Work"), proj("p2", "Thesis"), proj("p3", "Garden"));
    project.pins.projects.push("p1", "p2");
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await waitFor(() =>
      expect(within(sidebar).getAllByTestId("project-item").map((i) => i.textContent)).toEqual(["Thesis", "Work"]),
    );
    expect(within(sidebar).getByRole("heading", { level: 2, name: "Pinned" })).toBeTruthy();

    fireEvent.click(screen.getByTestId("open-projects"));
    const page = await screen.findByTestId("projects-page");
    const pin = within(page).getByRole("button", { name: "Pin Garden" });
    expect(pin.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(pin);
    await waitFor(() =>
      expect(within(sidebar).getAllByTestId("project-item").map((i) => i.textContent)).toEqual(["Garden", "Thesis", "Work"]),
    );
    expect(within(page).getByRole("button", { name: "Pin Garden" }).getAttribute("aria-pressed")).toBe("true");
    expect(project.pins.projects).toContain("p3");

    fireEvent.click(within(page).getByRole("button", { name: "Pin Garden" }));
    fireEvent.click(within(page).getByRole("button", { name: "Pin Thesis" }));
    fireEvent.click(within(page).getByRole("button", { name: "Pin Work" }));
    // The section goes away with the last pin: no heading, no empty line.
    await waitFor(() => expect(within(sidebar).queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull());
    expect(within(sidebar).queryAllByTestId("project-item")).toHaveLength(0);
    expect(within(sidebar).queryByText(/Nothing pinned/)).toBeNull();
  });

  it("pins a chat from its menu: Pinned appears after the projects, the chat leaves Recent, and Unpin brings it back (#1489)", async () => {
    const { api, projects, convs, project } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    project.pins.projects.push("p1");
    convs.push(conv("c1", "Draft", null, 30), conv("c2", "Notes", "p1", 20), conv("c3", "Ideas", null, 10));
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await within(sidebar).findByText("Draft");
    // A project is pinned, so the section is there; no chat is, so Recent holds all three.
    const recent = () => within(within(sidebar).getByRole("list", { name: "Recent" })).getAllByTestId("conversation-item").map((i) => i.textContent);
    expect(recent()).toEqual(["Draft", "Notes· Thesis", "Ideas"]);
    await chatMenuItem("Ideas", "Pin");
    await chatMenuItem("Notes", "Pin");
    await waitFor(() => expect(project.pins.chats).toEqual(["c2", "c3"]));
    const pinned = within(sidebar).getByRole("list", { name: "Pinned" });
    // Projects first, then the chats, newest pinned first; none of them is in Recent any more.
    await waitFor(() =>
      expect(within(pinned).getAllByRole("listitem").map((i) => i.textContent)).toEqual(["Thesis", "Notes· Thesis", "Ideas"]),
    );
    expect(recent()).toEqual(["Draft"]);
    // The menu of a pinned chat offers Unpin.
    await chatMenuItem("Notes", "Unpin");
    await waitFor(() => expect(project.pins.chats).toEqual(["c3"]));
    await waitFor(() => expect(recent()).toEqual(["Draft", "Notes· Thesis"]));
  });

  it("the Pinned section is only there while something is pinned, and pinning a chat is enough (#1489)", async () => {
    const { api, convs, project } = fakeApi();
    convs.push(conv("c1", "Draft", null, 30));
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await within(sidebar).findByText("Draft");
    expect(within(sidebar).queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull();
    expect(within(sidebar).queryByText(/Nothing pinned/)).toBeNull();
    await chatMenuItem("Draft", "Pin");
    expect(await within(sidebar).findByRole("heading", { level: 2, name: "Pinned" })).toBeTruthy();
    expect(project.pins.chats).toEqual(["c1"]);
    await chatMenuItem("Draft", "Unpin");
    await waitFor(() => expect(within(sidebar).queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull());
  });

  it("focus follows a chat to the other list when it is pinned or unpinned, and a polite line says so (#1489)", async () => {
    const { api, convs } = fakeApi();
    convs.push(conv("c1", "Draft", null, 30), conv("c2", "Ideas", null, 10));
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await within(sidebar).findByText("Ideas");
    await chatMenuItem("Ideas", "Pin");
    await waitFor(() => expect(document.activeElement?.getAttribute("data-conversation-id")).toBe("c2"));
    expect(within(sidebar).getByRole("status").textContent).toBe("Pinned Ideas");
    await chatMenuItem("Ideas", "Unpin");
    await waitFor(() => expect(within(sidebar).getByRole("status").textContent).toBe("Unpinned Ideas"));
    expect(document.activeElement?.getAttribute("data-conversation-id")).toBe("c2");
  });

  it("a pin that fails shows the reason and leaves the chat in Recent (#1489)", async () => {
    const { api, convs, project } = fakeApi();
    convs.push(conv("c1", "Draft", null, 30));
    project.failPin = true;
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await within(sidebar).findByText("Draft");
    await chatMenuItem("Draft", "Pin");
    expect(await screen.findByText(/Couldn't pin “Draft”/)).toBeTruthy();
    expect(within(sidebar).queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull();
    expect(within(sidebar).getAllByTestId("conversation-item")).toHaveLength(1);
  });

  it("an incognito chat has Pin switched off, with the reason (#1489)", async () => {
    const { api, convs } = fakeApi();
    convs.push({ ...conv("c1", "Private", null, 30), incognito: true });
    render(<App api={api} />);
    await chatMenu("Private");
    const item = screen.getByRole("menuitem", { name: /^Pin/ });
    expect(item.getAttribute("aria-disabled")).toBe("true");
    expect(item.textContent).toContain("Incognito chats can't be pinned");
  });

  it("pinned chats stay listed, once, when the projects fail to load (#1489)", async () => {
    const { api, convs, project } = fakeApi();
    convs.push(conv("c1", "Draft", null, 30), conv("c2", "Ideas", null, 10));
    project.pins.chats.push("c2");
    project.failList = true;
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    expect(await within(sidebar).findByText(/Couldn't load projects/)).toBeTruthy();
    expect(within(sidebar).getByRole("heading", { level: 2, name: "Pinned" })).toBeTruthy();
    expect(within(sidebar).getAllByText("Ideas")).toHaveLength(1);
    expect(within(sidebar).getAllByTestId("conversation-item")).toHaveLength(2);
  });

  it("pins the open chat from the title's menu (#1489)", async () => {
    const { api, convs, project } = fakeApi();
    convs.push(conv("c1", "Draft", null, 30));
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("conversation-item"));
    const trigger = await screen.findByTestId("titlebar-chat-menu");
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Pin" }));
    await waitFor(() => expect(project.pins.chats).toEqual(["c1"]));
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    expect(await screen.findByRole("menuitem", { name: "Unpin" })).toBeTruthy();
  });

  it("never lists a project that isn't pinned, even while its page is open (#1477)", async () => {
    const { api, projects, project } = fakeApi();
    projects.push(proj("p1", "Work"), proj("p2", "Thesis"));
    project.pins.projects.push("p1");
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await waitFor(() => expect(within(sidebar).getAllByTestId("project-item").map((i) => i.textContent)).toEqual(["Work"]));
    const projectsNav = within(sidebar).getByTestId("open-projects");
    expect(projectsNav.getAttribute("aria-current")).toBeNull();

    // An unpinned project's page: still one pinned row, and Projects is the current entry.
    fireEvent.click(projectsNav);
    const page = await screen.findByTestId("projects-page");
    fireEvent.click(within(page).getByRole("button", { name: "Thesis" }));
    await screen.findByRole("heading", { level: 1, name: "Thesis" });
    expect(within(sidebar).getAllByTestId("project-item").map((i) => i.textContent)).toEqual(["Work"]);
    expect(within(sidebar).queryByText("not pinned")).toBeNull();
    expect(projectsNav.getAttribute("aria-current")).toBe("page");

    // A pinned project's page: its own row is current, Projects is not.
    fireEvent.click(within(sidebar).getByTestId("project-item"));
    await screen.findByRole("heading", { level: 1, name: "Work" });
    expect(within(sidebar).getByTestId("project-item").getAttribute("aria-current")).toBe("page");
    expect(projectsNav.getAttribute("aria-current")).toBeNull();
  });

  it("never lists a project that isn't pinned, even while its page is open (#1477)", async () => {
    const { api, projects, project } = fakeApi();
    projects.push(proj("p1", "Work"), proj("p2", "Thesis"));
    project.pins.projects.push("p1");
    render(<App api={api} />);
    const sidebar = await screen.findByRole("navigation", { name: "Chats" });
    await waitFor(() => expect(within(sidebar).getAllByTestId("project-item").map((i) => i.textContent)).toEqual(["Work"]));
    const projectsNav = within(sidebar).getByTestId("open-projects");
    expect(projectsNav.getAttribute("aria-current")).toBeNull();

    // An unpinned project's page: still one pinned row, and Projects is the current entry.
    fireEvent.click(projectsNav);
    const page = await screen.findByTestId("projects-page");
    fireEvent.click(within(page).getByRole("button", { name: "Thesis" }));
    await screen.findByRole("heading", { level: 1, name: "Thesis" });
    expect(within(sidebar).getAllByTestId("project-item").map((i) => i.textContent)).toEqual(["Work"]);
    expect(within(sidebar).queryByText("not pinned")).toBeNull();
    expect(projectsNav.getAttribute("aria-current")).toBe("page");

    // A pinned project's page: its own row is current, Projects is not.
    fireEvent.click(within(sidebar).getByTestId("project-item"));
    await screen.findByRole("heading", { level: 1, name: "Work" });
    expect(within(sidebar).getByTestId("project-item").getAttribute("aria-current")).toBe("page");
    expect(projectsNav.getAttribute("aria-current")).toBeNull();
  });

  it("pins from the project's home, and the Projects page lists pinned ones first whatever the sort", async () => {
    const { api, projects } = fakeApi();
    projects.push(
      proj("p1", "Alpha", { created_at: 1, updated_at: 5 }),
      proj("p2", "Beta", { created_at: 2, updated_at: 9 }),
      proj("p3", "Gamma", { created_at: 3, updated_at: 1 }),
    );
    render(<App api={api} />);
    await openProject("Gamma");
    const toggle = screen.getByRole("button", { name: "Pin to sidebar" });
    expect(toggle.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(toggle);
    await waitFor(() => expect(screen.getByRole("button", { name: "Pin to sidebar" }).getAttribute("aria-pressed")).toBe("true"));
    fireEvent.click(screen.getByTestId("open-projects"));
    const page = await screen.findByTestId("projects-page");
    const order = () => within(page).getAllByTestId("project-row").map((r) => r.querySelector(".project-row-name")?.textContent);
    // Recent activity is the default; the pinned one leads the list.
    expect(order()).toEqual(["Gamma", "Beta", "Alpha"]);
    fireEvent.change(within(page).getByLabelText("Sort by"), { target: { value: "name" } });
    expect(order()).toEqual(["Gamma", "Alpha", "Beta"]);
    fireEvent.change(within(page).getByLabelText("Sort by"), { target: { value: "created" } });
    expect(order()).toEqual(["Gamma", "Beta", "Alpha"]);
  });

  it("searches names and instructions, counts the matches and offers Clear search when nothing matches", async () => {
    const { api, projects } = fakeApi();
    projects.push(
      proj("p1", "Thesis", { instructions: "Answer in British English." }),
      proj("p2", "Garden"),
      proj("p3", "Taxes", { instructions: "Keep receipts." }),
    );
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("open-projects"));
    const page = await screen.findByTestId("projects-page");
    expect(within(page).getAllByRole("status").map((x) => x.textContent)).toContain("3 projects");
    const search = within(page).getByLabelText("Search projects");
    fireEvent.change(search, { target: { value: "british" } });
    expect(within(page).getAllByTestId("project-row")).toHaveLength(1);
    expect(within(page).getAllByRole("status").map((x) => x.textContent)).toContain("1 of 3 projects");
    fireEvent.change(search, { target: { value: "zzz" } });
    expect(within(page).getByRole("heading", { level: 2, name: "No projects match “zzz”" })).toBeTruthy();
    fireEvent.click(within(page).getByRole("button", { name: "Clear search" }));
    expect(within(page).getAllByTestId("project-row")).toHaveLength(3);
  });

  it("puts a pinned chat first on the project's home, from the chat's menu", async () => {
    const { api, projects, convs, project } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "Newest", "p1", 30), conv("c2", "Middle", "p1", 20), conv("c3", "Oldest", "p1", 10));
    render(<App api={api} />);
    await openProject("Thesis");
    const titles = () => screen.getAllByTestId("project-chat").map((r) => r.querySelector(".project-chat-title")?.textContent);
    expect(titles()).toEqual(["Newest", "Middle", "Oldest"]);
    expect(screen.queryByRole("heading", { level: 2, name: "Pinned" })).toBeNull();
    await homeChatMenuItem("Oldest", "Pin chat");
    await waitFor(() => expect(titles()).toEqual(["Oldest", "Newest", "Middle"]));
    // The project's home has a Pinned list, and now the sidebar has one too.
    expect(screen.getAllByRole("heading", { level: 2, name: "Pinned" })).toHaveLength(2);
    expect(project.pins.chats).toEqual(["c3"]);
    await homeChatMenuItem("Oldest", "Unpin chat");
    await waitFor(() => expect(titles()).toEqual(["Newest", "Middle", "Oldest"]));
  });

  it("shows the latest chats and the rest behind Show all", async () => {
    const { api, projects, convs } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    for (let i = 1; i <= 8; i++) convs.push(conv(`c${i}`, `Chat ${i}`, "p1", 100 - i));
    render(<App api={api} />);
    await openProject("Thesis");
    expect(screen.getAllByTestId("project-chat")).toHaveLength(6);
    fireEvent.click(screen.getByRole("button", { name: "Show all 8 chats" }));
    expect(screen.getAllByTestId("project-chat")).toHaveLength(8);
  });

  it("summarises the instructions, files and definitions, and each link opens the settings", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis", { instructions: "Answer in British English." }));
    api.listDefinitions = async () => ({
      definitions: [
        def("d1", "term", "confirmed", { kind: "term" }),
        def("d2", "metric", "draft", { kind: "metric", file: "orders.csv", query: { op: "sum", measure: "amount" } }),
      ],
      files: [],
    });
    render(<App api={api} />);
    await openProject("Thesis");
    expect(await screen.findByText("Answer in British English.")).toBeTruthy();
    expect(await screen.findByText("1 term · 1 metric · 0 joins · 1 draft")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit instructions" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Instructions")));
  });

  it("keeps focus on the chat and says so when pinning moves it to another list", async () => {
    const { api, projects, convs } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "Newest", "p1", 30), conv("c2", "Oldest", "p1", 10));
    render(<App api={api} />);
    await openProject("Thesis");
    await homeChatMenuItem("Oldest", "Pin chat");
    await waitFor(() => expect(document.activeElement?.getAttribute("data-chat-id")).toBe("c2"));
    expect(within(screen.getByTestId("project-chats")).getByRole("status").textContent).toBe("Pinned Oldest");
  });

  it("after a failed pin, a later pin change doesn't pull focus back to the failed row", async () => {
    const { api, projects, convs, project } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "Newest", "p1", 30), conv("c2", "Oldest", "p1", 10));
    render(<App api={api} />);
    await openProject("Thesis");
    project.failPin = true;
    await homeChatMenuItem("Oldest", "Pin chat");
    expect(await screen.findByText(/Couldn't pin “Oldest”/)).toBeTruthy();
    project.failPin = false;
    const pin = screen.getByRole("button", { name: "Pin to sidebar" });
    pin.focus();
    fireEvent.click(pin);
    await waitFor(() => expect(pin.getAttribute("aria-pressed")).toBe("true"));
    expect(document.activeElement).toBe(pin);
  });

  it("keeps focus on the project's pin button and says so when pinning moves it to the other group", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("open-projects"));
    const page = await screen.findByTestId("projects-page");
    expect(document.activeElement).toBe(within(page).getByRole("heading", { level: 1, name: "Projects" }));
    fireEvent.click(within(page).getByRole("button", { name: "Pin Thesis" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(within(page).getByRole("button", { name: "Pin Thesis" })),
    );
    expect(within(page).getByRole("button", { name: "Pin Thesis" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(page).getAllByRole("status").map((x) => x.textContent)).toContain("Pinned Thesis");
  });

  it("shows the error and Retry on the Projects page too when projects can't load", async () => {
    const { api, project } = fakeApi();
    project.failList = true;
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("open-projects"));
    const page = await screen.findByTestId("projects-page");
    expect(await within(page).findByText(/Couldn't load projects/)).toBeTruthy();
    project.failList = false;
    fireEvent.click(within(page).getByRole("button", { name: "Retry" }));
    expect(await within(page).findByRole("heading", { level: 2, name: "No projects yet" })).toBeTruthy();
  });

  it("keeps the typed message and says why when the chat can't be created from the project's home", async () => {
    const { api, projects } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    api.createConversation = async () => {
      throw { code: "storage", message: "Could not read or write local data." };
    };
    render(<App api={api} />);
    await openProject("Thesis");
    const box = (await screen.findByPlaceholderText("Start a chat in Thesis")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Outline chapter 2" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByText(/Couldn't start the chat/)).toBeTruthy();
    expect(((await screen.findByPlaceholderText("Start a chat in Thesis")) as HTMLTextAreaElement).value).toBe("Outline chapter 2");
    expect((screen.getByRole("button", { name: "Send message" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("opens the chat with the reason, and the message back in the box, when the first answer can't start", async () => {
    const { api, projects, created } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    api.sendMessage = async () => {
      throw { code: "model_unavailable", message: "The model isn't available." };
    };
    render(<App api={api} />);
    await openProject("Thesis");
    const box = await screen.findByPlaceholderText("Start a chat in Thesis");
    fireEvent.change(box, { target: { value: "Outline chapter 2" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(created).toEqual(["p1"]));
    expect(await screen.findByText("The model isn't available.")).toBeTruthy();
    expect(((await screen.findByLabelText("Message")) as HTMLTextAreaElement).value).toBe("Outline chapter 2");
  });

  it("deletes and renames a chat from the project's home", async () => {
    const { api, projects, convs, project } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "Notes", "p1"));
    render(<App api={api} />);
    await openProject("Thesis");
    await homeChatMenuItem("Notes", "Rename");
    const input = await screen.findByLabelText("Chat name");
    fireEvent.change(input, { target: { value: "Final notes" } });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.submit(input.closest("form")!);
    await waitFor(() => expect(project.renames).toEqual([["c1", "Final notes"]]));
    // Renaming hands focus back to the chat's row on the next frame; a menu opened before that
    // loses focus and closes. The renders before it can pass 1 s on a loaded machine.
    await waitFor(
      () =>
        expect(document.activeElement).toBe(
          within(screen.getByTestId("project-chats")).getByRole("button", { name: /^Final notes/ }),
        ),
      { timeout: 4_000 },
    );
    await homeChatMenuItem("Final notes", "Delete");
    expect(await screen.findByText("Deleted “Final notes”")).toBeTruthy();
    // The project's home stays open.
    expect(screen.getByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
    await waitFor(() => expect(screen.queryAllByTestId("project-chat")).toHaveLength(0));
  });

  it("removes a chat from its project from the project's home", async () => {
    const { api, projects, convs } = fakeApi();
    projects.push(proj("p1", "Thesis"));
    convs.push(conv("c1", "Notes", "p1"));
    render(<App api={api} />);
    await openProject("Thesis");
    await homeChatMenuItem("Notes", "Remove from project");
    expect(await screen.findByText("Removed from “Thesis”")).toBeTruthy();
    await waitFor(() => expect(screen.queryAllByTestId("project-chat")).toHaveLength(0));
  });
});

describe("Settings quick fixes (#174 review)", () => {
  it("shows General even when the model catalogue can't load; only Models shows the error", async () => {
    const { api } = fakeApi();
    const list = api.listModels;
    let broken = true;
    api.listModels = async () => {
      if (broken) throw { code: "storage", message: "Could not read or write local data." };
      return list();
    };
    render(<App api={api} />);
    await openSettings("General");
    expect(await screen.findByRole("button", { name: "Delete all local data" })).toBeTruthy();
    expect(screen.queryByText(/Couldn't load your models/)).toBeNull();
    settingsSection("Models");
    expect(await screen.findByText(/Couldn't load your models/)).toBeTruthy();
    broken = false;
    fireEvent.click(screen.getAllByRole("button", { name: "Retry" }).at(-1)!);
    await waitFor(() => expect(screen.queryByText(/Couldn't load your models/)).toBeNull());
  });

  it("hides the artifact pane while Settings is open and brings it back for the chat", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    expect(await screen.findByTestId("artifact-pane")).toBeTruthy();
    await openSettings("General");
    expect(screen.queryByTestId("artifact-pane")).toBeNull();
    expect(screen.queryByRole("button", { name: "Hide artifacts" })).toBeNull();
    expect(document.querySelector(".app")?.classList.contains("artifacts-open")).toBe(false);
    fireEvent.click(screen.getByTestId("new-chat"));
    expect(await screen.findByTestId("artifact-pane")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hide artifacts" })).toBeTruthy();
  });

  // jsdom lays nothing out, so where the box sits is in titlebar-layout.test.ts (the CSS) and was
  // measured in a browser; this is the markup that CSS relies on (#1113).
  it("keeps the title and the model chip in one box, apart from the bar's buttons, pane open or closed", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    expect(await screen.findByTestId("artifact-pane")).toBeTruthy();
    const bar = screen.getByRole("banner");
    const inBox = (el: HTMLElement) => bar.querySelector(".titlebar-main")!.contains(el);
    const check = () => {
      const chip = screen.getByRole("button", { name: /^Model for this chat:/ });
      expect(inBox(chip)).toBe(true);
      expect(inBox(bar.querySelector(".titlebar-title")!)).toBe(true);
      expect(inBox(screen.getByRole("button", { name: /sidebar$/ }))).toBe(false);
      expect(inBox(screen.getByRole("button", { name: /artifacts$/ }))).toBe(false);
    };
    check();
    fireEvent.click(screen.getByRole("button", { name: "Hide artifacts" }));
    expect(document.querySelector(".app")?.classList.contains("artifacts-open")).toBe(false);
    check();
    fireEvent.click(screen.getByRole("button", { name: "Hide sidebar" }));
    expect(document.querySelector(".app")?.classList.contains("sidebar-collapsed")).toBe(true);
    check();
  });
});

describe("Move a chat into or out of a project (#136)", () => {
  const setup = () => {
    const f = fakeApi();
    f.projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
    f.projects.push({ id: "p2", name: "Work", instructions: "", created_at: 0, updated_at: 0 });
    f.convs.push({ id: "c1", title: "Loose chat", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
    return f;
  };
  // From the chat title's menu in the top bar (ChatTopBar, ChatMenu).
  const openTitleMenu = async () => {
    const trigger = await screen.findByTestId("titlebar-chat-menu");
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    await screen.findByRole("menu");
    return trigger;
  };
  const openMoveSub = async () => {
    await openTitleMenu();
    // The entry needs the project list, which may still be loading when the menu opens.
    const sub = await screen.findByRole("menuitem", { name: /^Move to project/ }, { timeout: 4_000 });
    sub.focus();
    // Radix can drop a key sent while it still moves focus into the menu: send it until the
    // submenu is open.
    await waitFor(
      () => {
        if (sub.getAttribute("aria-expanded") !== "true") fireEvent.keyDown(sub, { key: "ArrowRight" });
        expect(sub.getAttribute("aria-expanded")).toBe("true");
      },
      { timeout: 4_000 },
    );
  };
  const pick = async (name: string) => {
    await openMoveSub();
    fireEvent.click(await screen.findByRole("menuitemradio", { name }));
  };
  const inProject = (name: string) => screen.findByRole("button", { name: `Open project ${name}` });

  it("moves the open chat into a project, shows it there, and Undo moves it back", async () => {
    const { api, project, convs } = setup();
    render(<App api={api} />);
    expect(await screen.findByText("Loose chat", { selector: ".titlebar-title .chat-path-text" })).toBeTruthy();
    await pick("Thesis");
    expect(await screen.findByText("Moved to “Thesis”")).toBeTruthy();
    expect(project.moves).toEqual([["c1", "p1"]]);
    expect(await inProject("Thesis")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(project.moves).toEqual([["c1", "p1"], ["c1", null]]));
    await waitFor(() => expect(convs[0]?.project_id).toBeNull());
    expect(await screen.findByText("Loose chat", { selector: ".titlebar-title .chat-path-text" })).toBeTruthy();
  });

  it("moves a chat out of its project", async () => {
    const { api, project, convs } = setup();
    convs[0]!.project_id = "p2";
    render(<App api={api} />);
    expect(await inProject("Work")).toBeTruthy();
    await pick("No project");
    expect(await screen.findByText("Removed from “Work”")).toBeTruthy();
    expect(project.moves).toEqual([["c1", null]]);
  });

  it("says so when the project is gone, and the chat stays where it was", async () => {
    const { api, projects, convs } = setup();
    render(<App api={api} />);
    await screen.findByText("Loose chat", { selector: ".titlebar-title .chat-path-text" });
    projects.splice(0, 1); // Thesis deleted elsewhere
    await pick("Thesis");
    expect(await screen.findByText(/Couldn't move the chat. This project was deleted./)).toBeTruthy();
    expect(convs[0]?.project_id).toBeNull();
  });

  it("a new chat starts in the project picked before the first message", async () => {
    const { api, created, convs } = setup();
    convs.length = 0;
    render(<App api={api} />);
    await pick("Work");
    expect(await inProject("Work")).toBeTruthy();
    expect(screen.getByTestId("titlebar-chat-menu").textContent).toBe("New chat");
    const box = screen.getByLabelText("Message");
    fireEvent.change(box, { target: { value: "Plan the week" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(created).toEqual(["p2"]));
  });

  it("has no project picker in the composer; the title's menu offers New project… when there are none", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await screen.findByLabelText("Message");
    expect(screen.queryByTestId("project-picker")).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Project" })).toBeNull();
    await openMoveSub();
    expect(screen.getAllByRole("menuitemradio").map((i) => i.textContent)).toEqual(["No project"]);
    expect(screen.getByRole("menuitem", { name: "New project…" })).toBeTruthy();
  });

  it("shows the project before the title, and the project opens its home", async () => {
    const { api, convs } = setup();
    convs[0]!.project_id = "p1";
    render(<App api={api} />);
    fireEvent.click(await inProject("Thesis"));
    expect(await screen.findByRole("heading", { level: 1, name: "Thesis" })).toBeTruthy();
  });

  it("the title's menu has the sidebar's entries, names the current project, and Esc returns focus", async () => {
    const { api, convs } = setup();
    convs[0]!.project_id = "p2";
    render(<App api={api} />);
    const trigger = await openTitleMenu();
    expect(trigger.getAttribute("aria-label")).toBe("Loose chat, chat actions");
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Pin", "Rename", "Move to projectWork", "Export chat…", "Delete"]);
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it("renames from the title: F2 opens the field, Enter saves, focus goes back to the title", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    const trigger = await screen.findByTestId("titlebar-chat-menu");
    fireEvent.keyDown(trigger, { key: "F2" });
    const input = (await screen.findByLabelText("Chat name")) as HTMLInputElement;
    await waitFor(() => expect(document.activeElement).toBe(input));
    fireEvent.change(input, { target: { value: "Final report" } });
    fireEvent.submit(input.closest("form")!);
    await waitFor(() => expect(project.renames).toEqual([["c1", "Final report"]]));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("titlebar-chat-menu")));
    expect(screen.getByTestId("titlebar-chat-menu").textContent).toBe("Final report");
  });

  it("a new chat can be moved, but not renamed, exported or deleted, from the title", async () => {
    const { api, convs } = setup();
    convs.length = 0;
    render(<App api={api} />);
    await openTitleMenu();
    for (const name of ["Pin", "Rename", "Export chat", "Delete"]) {
      const item = screen.getByRole("menuitem", { name: new RegExp(`^${name}`) });
      expect(item.getAttribute("aria-disabled")).toBe("true");
      expect(item.textContent).toContain("Send a message first");
    }
  });

  it("deletes the open chat from the title, with Undo", async () => {
    const { api } = setup();
    render(<App api={api} />);
    await openTitleMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: "Delete" }));
    expect(await screen.findByText("Deleted “Loose chat”")).toBeTruthy();
    // Focus moves to New chat on the next frame, found by a document lookup: wait for it, so
    // it can't land in the next test's window and close a menu there.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("new-chat")));
  });

  it("New project… moves the chat into the project once it is created", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    await openMoveSub();
    // The submenu opens on the next tick: wait for it rather than racing it.
    // Several renders and fake calls in a row: under a loaded machine they can pass 1 s.
    const slow = { timeout: 4_000 };
    fireEvent.click(await screen.findByRole("menuitem", { name: "New project…" }, slow));
    fireEvent.change(await screen.findByLabelText("Name", {}, slow), { target: { value: "Taxes" } });
    fireEvent.click(screen.getByRole("button", { name: "Create project" }));
    expect(await screen.findByText("Moved to “Taxes”", {}, slow)).toBeTruthy();
    expect(project.moves.at(-1)?.[0]).toBe("c1");
  });

  it("an abandoned New project… moves nothing when a project is created later from elsewhere", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    await openMoveSub();
    fireEvent.click(await screen.findByRole("menuitem", { name: "New project…" }));
    await screen.findByLabelText("Name");
    // Leave the form without creating, then start a project from the Projects page.
    fireEvent.click(within(screen.getByRole("navigation", { name: "Chats" })).getByRole("button", { name: /^Projects$/ }));
    fireEvent.click(await screen.findByRole("button", { name: "New project" }));
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "Taxes" } });
    fireEvent.click(screen.getByRole("button", { name: "Create project" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Taxes" })).toBeTruthy();
    expect(project.moves).toEqual([]);
    expect(screen.queryByText("Moved to “Taxes”")).toBeNull();
  });

  it("New project… from a new chat: the first message creates the chat in that project", async () => {
    const { api, convs, created } = setup();
    convs.length = 0;
    render(<App api={api} />);
    await openMoveSub();
    fireEvent.click(await screen.findByRole("menuitem", { name: "New project…" }));
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "Taxes" } });
    fireEvent.click(screen.getByRole("button", { name: "Create project" }));
    // Back in the new chat, already in the project.
    expect(await inProject("Taxes")).toBeTruthy();
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "First question" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(created).toHaveLength(1));
    const taxes = (await api.listProjects()).find((x) => x.name === "Taxes");
    expect(created[0]).toBe(taxes?.id);
  });

  it("a new chat moved to an existing project is created there by its first message", async () => {
    const { api, convs, created } = setup();
    convs.length = 0;
    render(<App api={api} />);
    await pick("Thesis");
    expect(await inProject("Thesis")).toBeTruthy();
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "First question" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(created).toEqual(["p1"]));
  });

  it("F2 in the composer doesn't start renaming the chat", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    await screen.findByTestId("titlebar-chat-menu");
    const box = await screen.findByLabelText("Message");
    box.focus();
    fireEvent.keyDown(box, { key: "F2" });
    expect(screen.queryByLabelText("Chat name")).toBeNull();
    expect(document.activeElement).toBe(box);
    expect(project.renames).toEqual([]);
  });

  it("Esc in the title's rename cancels without saving and returns focus to the title", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    fireEvent.keyDown(await screen.findByTestId("titlebar-chat-menu"), { key: "F2" });
    const input = (await screen.findByLabelText("Chat name")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "Something else" } });
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => expect(screen.queryByLabelText("Chat name")).toBeNull());
    expect(project.renames).toEqual([]);
    expect(screen.getByTestId("titlebar-chat-menu").textContent).toBe("Loose chat");
    await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("titlebar-chat-menu")));
  });
});

describe("Sidebar chat menu (#166)", () => {
  const setup = () => {
    const f = fakeApi();
    f.projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
    f.convs.push({ id: "c1", title: "Draft", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
    return f;
  };

  it("opens from the keyboard, moves with the arrow keys, and Esc returns focus to the trigger", async () => {
    const { api } = setup();
    render(<App api={api} />);
    const trigger = await chatMenu("Draft");
    const items = screen.getAllByRole("menuitem").map((i) => i.textContent);
    expect(items).toEqual(["Pin", "Rename", "Move to project", "Export chat…", "Delete"]);
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it("moves a chat into a project from the submenu, with Undo", async () => {
    const { api, project, convs } = setup();
    render(<App api={api} />);
    await chatMenu("Draft");
    const sub = screen.getByRole("menuitem", { name: "Move to project" });
    sub.focus();
    fireEvent.keyDown(sub, { key: "ArrowRight" });
    fireEvent.click(await screen.findByRole("menuitemradio", { name: "Thesis" }));
    expect(await screen.findByText("Moved to “Thesis”")).toBeTruthy();
    expect(project.moves).toEqual([["c1", "p1"]]);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(convs[0]?.project_id).toBeNull());
  });

  it("renames inline: Enter saves, and focus goes back to the row", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    await chatMenuItem("Draft", "Rename");
    const input = (await screen.findByLabelText("Chat name")) as HTMLInputElement;
    await waitFor(() => expect(document.activeElement).toBe(input));
    fireEvent.change(input, { target: { value: "Final report" } });
    fireEvent.submit(input.closest("form")!);
    expect(await screen.findByRole("button", { name: "Final report" })).toBeTruthy();
    expect(project.renames).toEqual([["c1", "Final report"]]);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Final report" })));
  });

  it("Esc cancels a rename without saving", async () => {
    const { api, project } = setup();
    render(<App api={api} />);
    await chatMenuItem("Draft", "Rename");
    const input = await screen.findByLabelText("Chat name");
    fireEvent.change(input, { target: { value: "Something else" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(await screen.findByRole("button", { name: "Draft" })).toBeTruthy();
    expect(project.renames).toEqual([]);
  });

  it("keeps the typed name and says why when renaming fails, and refuses an empty name", async () => {
    const { api } = setup();
    api.renameConversation = async () => {
      throw { code: "storage", message: "Could not read or write local data." };
    };
    render(<App api={api} />);
    await chatMenuItem("Draft", "Rename");
    const input = (await screen.findByLabelText("Chat name")) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.submit(input.closest("form")!);
    expect(await screen.findByText("A chat name is 1–200 characters.")).toBeTruthy();
    fireEvent.change(input, { target: { value: "Final report" } });
    fireEvent.submit(input.closest("form")!);
    expect(await screen.findByText(/Couldn't rename the chat. Could not read or write local data./)).toBeTruthy();
    expect(input.value).toBe("Final report");
    expect(input.getAttribute("aria-invalid")).toBe("true");
  });

  it("deletes from the menu with Undo, and focus moves to New chat", async () => {
    const { api } = setup();
    render(<App api={api} />);
    await chatMenuItem("Draft", "Delete");
    expect(await screen.findByText("Deleted “Draft”")).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("new-chat")));
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: "Draft" })).toBeTruthy();
  });

  it("keeps Move to project when there are no projects, for New project…", async () => {
    const { api, convs } = fakeApi();
    convs.push({ id: "c1", title: "Draft", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
    render(<App api={api} />);
    await chatMenu("Draft");
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Pin", "Rename", "Move to project", "Export chat…", "Delete"]);
  });
});

describe("No silent fallbacks (#141)", () => {
  const fail = () => {
    throw { code: "storage", message: "Could not read or write local data." };
  };

  it("says chats can't start when the assistant's instructions didn't load", async () => {
    const { api } = fakeApi();
    const info = api.appInfo;
    api.appInfo = async () => ({ ...(await info()), agent_error: "the skills folder wasn't found" });
    render(<App api={api} />);
    const banner = await screen.findByTestId("agent-error");
    expect(banner.textContent).toContain("chats can't start");
    expect(banner.textContent).toContain("the skills folder wasn't found");
    expect(within(banner).getByRole("button", { name: "Report a problem" })).toBeTruthy();
  });

  it("shows the list's error, not a guessed list, if reloading after deleting a chat fails", async () => {
    const { api, convs } = fakeApi();
    convs.push({ id: "c1", title: "Gone", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
    convs.push({ id: "c2", title: "Kept", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
    render(<App api={api} />);
    await chatMenu("Gone");
    api.listConversations = async () => fail();
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    expect(await screen.findByText(/Couldn't load chats/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Kept" })).toBeNull();
  });

  it("keeps the AI notice and says so when dismissing it can't be saved", async () => {
    const { api } = fakeApi();
    api.updateSettings = async () => fail();
    render(<App api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    expect(await screen.findByText(/Couldn't save that you've read the notice/)).toBeTruthy();
    expect(screen.getByText(/Almend lets you chat with AI models you choose/)).toBeTruthy();
  });

  it("the first-run card starts the tour, saves that the notice was read and shows the checklist", async () => {
    const { api } = fakeApi();
    let saved: Settings | null = null;
    const update = api.updateSettings;
    api.updateSettings = async (s) => {
      saved = s;
      return update(s);
    };
    render(<App api={api} />);
    expect(await screen.findByTestId("tour-start")).toBeTruthy();
    // The sidebar has no checklist until the tour starts.
    expect(screen.queryByTestId("tour-card")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Take the tour" }));
    expect(await screen.findByTestId("tour-card")).toBeTruthy();
    expect(screen.queryByTestId("tour-start")).toBeNull();
    expect(saved).toMatchObject({ ai_notice_seen: true });
    expect((await api.getTour()).status).toBe("started");
    // Nothing was chosen, sent or downloaded for the person.
    expect(screen.getByTestId("tour-progress").textContent).toBe("1 of 4 essentials done");
  });

  it("Not now keeps the checklist out of the way and the tour can be replayed from Settings", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    await waitFor(() => expect(screen.queryByTestId("tour-start")).toBeNull());
    expect(screen.queryByTestId("tour-card")).toBeNull();
    expect((await api.getTour()).status).toBe("new");
    await openSettings("About");
    fireEvent.click(await screen.findByTestId("tour-replay"));
    expect(await screen.findByTestId("tour-card")).toBeTruthy();
    expect((await api.getTour()).status).toBe("started");
  });

  it.each(["de", "ar", "fa"] as const)("the tour starts and is replayed from Settings in %s, with only its own surfaces right to left", async (lang) => {
    const t = tourText(lang);
    const { api } = fakeApi();
    render(
      <LangContext.Provider value={lang}>
        <App api={api} />
      </LangContext.Provider>,
    );
    const start = await screen.findByTestId("tour-start");
    expect(start.getAttribute("dir")).toBe(dirOf(lang));
    expect(within(start).getByRole("heading").textContent).toBe(t.start.title);
    fireEvent.click(within(start).getByRole("button", { name: t.start.take }));
    expect((await screen.findByTestId("tour-card")).getAttribute("dir")).toBe(dirOf(lang));
    // The rest of the app keeps its own direction.
    expect(document.documentElement.getAttribute("dir")).toBeNull();
    expect(screen.getByRole("navigation", { name: "Chats" }).closest("[dir='rtl']")).toBeNull();
    await openSettings("About");
    const replay = await screen.findByTestId("tour-replay");
    expect(replay.textContent).toBe(t.settings.replay);
    expect(replay.getAttribute("dir")).toBe(dirOf(lang));
    expect(await screen.findByText(t.settings.about)).toBeTruthy();
  });

  describe("example prompts on a new chat", () => {
    const EXAMPLES = [
      "Explain how a hash map works, with a short Rust example",
      "Draft a polite reply declining a meeting",
      "Give me a checklist for reviewing a pull request",
    ];

    it("an example goes into the message box with focus there, and nothing is sent until Enter", async () => {
      const { api } = fakeApi();
      const sent: string[] = [];
      const send = api.sendMessage;
      api.sendMessage = async (id, text, onEvent) => {
        sent.push(text);
        return send(id, text, onEvent);
      };
      render(<App api={api} />);
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      const list = screen.getByRole("list", { name: "Example prompts" });
      const buttons = within(list).getAllByRole("button");
      expect(buttons.map((b) => b.textContent)).toEqual(EXAMPLES);
      // Real buttons: Tab reaches them, Enter and Space select them.
      for (const b of buttons) expect((b as HTMLButtonElement).type).toBe("button");

      fireEvent.click(buttons[1]!);
      expect(box.value).toBe(EXAMPLES[1]);
      expect(document.activeElement).toBe(box);
      await new Promise((r) => setTimeout(r, 50));
      expect(sent).toEqual([]);
      // Another example replaces it.
      fireEvent.click(buttons[2]!);
      expect(box.value).toBe(EXAMPLES[2]);

      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(sent).toEqual([EXAMPLES[2]]));
      expect(box.value).toBe("");
    });
  });

  it("shows the first-run notice on its own when the tour's saved state can't be read", async () => {
    const { api } = fakeApi();
    api.getTour = async () => fail();
    render(<App api={api} />);
    expect(await screen.findByRole("button", { name: "Got it" })).toBeTruthy();
    expect(screen.queryByTestId("tour-start")).toBeNull();
    expect(screen.queryByTestId("tour-card")).toBeNull();
  });

  it("shows a model-list error with Retry instead of a stale catalog", async () => {
    const { api } = fakeApi();
    const list = api.listModels;
    let broken = true;
    api.listModels = async () => (broken ? fail() : list());
    render(<App api={api} />);
    const banner = await screen.findByTestId("catalog-error");
    expect(banner.textContent).toContain("Couldn't load your models.");
    broken = false;
    fireEvent.click(within(banner).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByTestId("catalog-error")).toBeNull());
  });

  it("says so when the saved answer can't be loaded after it finishes", async () => {
    const { api, emit } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "Hello" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    api.listMessages = async () => fail();
    act(() => {
      emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hi" });
      emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
    });
    expect(await screen.findByText(/Couldn't load the saved answer/)).toBeTruthy();
  });

  it("says almend:// links can't open when watching for them fails", async () => {
    const { api } = fakeApi();
    api.watchAddLinks = async () => fail();
    render(<App api={api} />);
    expect(await screen.findByText(/almend:\/\/ links can't open in this window/)).toBeTruthy();
  });

  it("shows an error with Retry when the models on this device can't be loaded", async () => {
    const { api } = fakeApi();
    const watch = api.watchLocalModels;
    let broken = true;
    api.watchLocalModels = async (cb) => (broken ? fail() : watch(cb));
    render(<App api={api} />);
    await openSettings("Models");
    expect(await screen.findByText(/Couldn't load the models on this device/)).toBeTruthy();
    expect(screen.queryByText("No models in the catalogue.")).toBeNull();
    broken = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByText(/Couldn't load the models on this device/)).toBeNull());
  });
});

describe("Settings sections (#174)", () => {
  it("lists General first, marks the open section, and moves with the arrow keys", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("General");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    const items = within(nav).getAllByRole("button");
    expect(items.map((b) => b.textContent)).toEqual(["General", "Models", "Voice", "Tools", "Activity", "Performance", "Skills", "Memory", "Devices", "Plan", "About"]);
    expect(items[0]!.getAttribute("aria-current")).toBe("page");
    // Roving focus: only the open section is in the Tab order.
    expect(items.map((b) => b.tabIndex)).toEqual([0, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1]);
    items[0]!.focus();
    fireEvent.keyDown(items[0]!, { key: "ArrowDown" });
    expect(await screen.findByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
    await waitFor(() => expect(document.activeElement?.textContent).toBe("Models"));
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    expect(await screen.findByRole("heading", { level: 1, name: "About" })).toBeTruthy();
    fireEvent.keyDown(document.activeElement!, { key: "Home" });
    expect(await screen.findByRole("heading", { level: 1, name: "General" })).toBeTruthy();
  });

  it("leaves out Plan, and keeps Devices, in a build without the paid features", async () => {
    const { api } = fakeApi();
    api.buildFeatures = async () => ({ paid: false });
    render(<App api={api} />);
    await openSettings("General");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    await waitFor(() =>
      expect(within(nav).getAllByRole("button").map((b) => b.textContent)).toEqual([
        "General",
        "Models",
        "Voice",
        "Tools",
        "Activity",
        "Performance",
        "Skills",
        "Memory",
        "Devices",
        "About",
      ]),
    );
  });

  it("shows Add-ons only in a build with add-ons", async () => {
    const { api } = fakeApi();
    api.addonsList = async () => [
      {
        id: "brief",
        name: "Daily brief",
        version: "1.0.0",
        state: "running",
        reason: null,
        needs_consent: false,
        waiting: 0,
        has_jobs: false,
        cloud_refused: null,
        cloud_review: false,
        budget_reached: null,
      },
    ];
    render(<App api={api} />);
    await openSettings("General");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    await waitFor(() =>
      expect(within(nav).getAllByRole("button").map((b) => b.textContent)).toEqual([
        "General",
        "Models",
        "Voice",
        "Tools",
        "Activity",
        "Performance",
        "Skills",
        "Memory",
        "Devices",
        "Plan",
        "Add-ons",
        "About",
      ]),
    );
  });

  it("opens an add-on's view from its sidebar entry and draws it again when the add-on asks", async () => {
    const { api } = fakeApi();
    let n = 0;
    let changed: (addon: string, view: string) => void = () => {};
    api.addonViews = async () => [
      { addon: "brief", addon_name: "Brief", view: "today", title: "Morning brief", placement: "sidebar" },
    ];
    api.addonViewRender = async () => ({
      title: "Morning brief",
      blocks: [{ kind: "text", text: `Drawn ${++n}` }],
    });
    api.addonViewsWatch = async (f) => {
      changed = f;
      return null;
    };
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("addon-view-item"));
    expect(await screen.findByText("Drawn 1")).toBeTruthy();
    expect(screen.getByText("From Brief")).toBeTruthy();
    act(() => changed("brief", "today"));
    expect(await screen.findByText("Drawn 2")).toBeTruthy();
  });

  it("opens Tools and Skills on their own pages", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("Tools");
    expect(await screen.findByRole("button", { name: "Add tool server" })).toBeTruthy();
    settingsSection("Skills");
    expect(await screen.findByRole("heading", { level: 1, name: "Skills" })).toBeTruthy();
    // Skills moved out of General.
    settingsSection("General");
    await screen.findByRole("heading", { level: 1, name: "General" });
    expect(screen.queryByRole("heading", { level: 2, name: "Skills" })).toBeNull();
  });

  it("remembers the last page and opens it again from the sidebar and ⌘,", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("Models");
    fireEvent.click(screen.getByRole("tab", { name: "Providers" }));
    settingsSection("Models");
    fireEvent.click(screen.getByTestId("new-chat"));
    await screen.findByLabelText("Message");
    fireEvent.click(screen.getByRole("button", { name: /^Settings/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Providers" }).getAttribute("aria-selected")).toBe("true");
    fireEvent.click(screen.getByTestId("new-chat"));
    await screen.findByLabelText("Message");
    fireEvent.keyDown(window, { key: ",", metaKey: true, ctrlKey: true });
    expect(await screen.findByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
  });

  it("stays in Settings when it is opened while the chat list is still loading", async () => {
    const { api } = fakeApi();
    let release: () => void = () => {};
    const list = api.listConversations;
    api.listConversations = () => new Promise((resolve) => (release = () => void list().then(resolve)));
    render(<App api={api} />);
    await openSettings("Models");
    await act(async () => release());
    expect(screen.getByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Model servers" })).toBeTruthy();
  });

  it("moves between the Models tabs with the arrow keys, Home and End", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("Models");
    const device = screen.getByRole("tab", { name: "On this device" });
    device.focus();
    fireEvent.keyDown(device, { key: "ArrowRight" });
    const servers = screen.getByRole("tab", { name: "Model servers" });
    expect(servers.getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(servers);
    expect(screen.getByRole("tabpanel").getAttribute("aria-labelledby")).toBe("models-tab-servers");
    expect(within(screen.getByRole("tabpanel")).getByRole("button", { name: "Add model server" })).toBeTruthy();
    fireEvent.keyDown(servers, { key: "ArrowRight" });
    const providers = screen.getByRole("tab", { name: "Providers" });
    expect(providers.getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("tabpanel").getAttribute("aria-labelledby")).toBe("models-tab-providers");
    fireEvent.keyDown(providers, { key: "Home" });
    expect(screen.getByRole("tab", { name: "On this device" }).getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    expect(screen.getByRole("tab", { name: "Providers" }).getAttribute("aria-selected")).toBe("true");
  });

  it("offers a select for the section on narrow windows", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    await openSettings("General");
    const select = screen.getByLabelText("Settings section") as HTMLSelectElement;
    expect(select.value).toBe("general");
    fireEvent.change(select, { target: { value: "tools" } });
    expect(await screen.findByRole("heading", { level: 1, name: "Tools" })).toBeTruthy();
  });

  it("has one Settings entry in the app sidebar", async () => {
    const { api } = fakeApi();
    render(<App api={api} />);
    const side = await screen.findByRole("navigation", { name: "Chats" });
    expect(within(side).queryByRole("button", { name: "Models" })).toBeNull();
    expect(within(side).getByRole("button", { name: /^Settings/ })).toBeTruthy();
  });
});

describe("System keychain state in Settings (#200)", () => {
  const NO_KEYCHAIN = "No system keychain found. Install GNOME Keyring or KWallet to save API keys.";

  /** A catalog whose keychain failed: every key state unknown, the reason once. */
  function failing(api: Api, keychain: ModelCatalog["keychain"]) {
    const list = api.listModels;
    const broken = async () => {
      const c = await list();
      return {
        ...c,
        keychain,
        providers: c.providers.map((p) => ({ ...p, key: "unknown" as const })),
      };
    };
    api.listModels = broken;
    api.checkKeys = broken;
  }

  for (const [state, message] of [
    ["unavailable", NO_KEYCHAIN],
    ["denied", "Almend wasn't allowed to read your system keychain, so it can't tell which API keys are saved."],
  ] as const) {
    it(`says why keys can't be checked when the keychain is ${state}, never "No key yet"`, async () => {
      const { api } = fakeApi();
      failing(api, { state, message });
      render(<App api={api} />);
      await openSettings("Models");
      fireEvent.click(screen.getByRole("tab", { name: "Providers" }));
      expect(await screen.findByText(message)).toBeTruthy();
      expect(screen.getAllByText("Can't tell").length).toBeGreaterThan(0);
      expect(screen.queryByText("No key")).toBeNull();
      expect(screen.queryByRole("button", { name: /Remove key/ })).toBeNull();
      // The key dialog says why too.
      fireEvent.click(screen.getByRole("button", { name: "Set key for OpenAI" }));
      expect(await screen.findByText(/Can't tell whether a key is saved/)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Close" }));
      // The same message on the Model servers tab, with Retry.
      fireEvent.click(screen.getByRole("tab", { name: "Model servers" }));
      expect(await screen.findByText(message)).toBeTruthy();
      expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    });
  }

  it("shows the list at once while the keychain is checked, then the keychain's answer", async () => {
    const { api } = fakeApi();
    const list = api.listModels;
    api.listModels = async () => {
      const c = await list();
      return { ...c, keychain: { state: "checking" }, providers: c.providers.map((p) => ({ ...p, key: "unknown" as const })) };
    };
    let answer: () => void = () => {};
    api.checkKeys = () => new Promise((resolve) => (answer = () => void list().then(resolve)));
    render(<App api={api} />);
    await openSettings("Models");
    fireEvent.click(screen.getByRole("tab", { name: "Providers" }));
    expect(await screen.findByText("Checking your system keychain for saved keys…")).toBeTruthy();
    expect(screen.getAllByTestId("provider").length).toBeGreaterThan(0);
    await act(async () => answer());
    expect((await screen.findAllByText("No key")).length).toBeGreaterThan(0);
    expect(screen.queryByText(/Checking your system keychain/)).toBeNull();
  });

  it("chat says the keychain can't be read instead of \"No model connected\"", async () => {
    const { api } = fakeApi();
    failing(api, { state: "unavailable", message: NO_KEYCHAIN });
    const broken = api.listModels;
    api.appInfo = async () => ({ version: "0.1.0", dev_fake_model: false, data_dir: "/tmp", models_dir: "/tmp/models", updates: "off" });
    api.listModels = api.checkKeys = async () => ({ ...(await broken()), models: [] });
    render(<App api={api} />);
    expect(await screen.findByText(NO_KEYCHAIN)).toBeTruthy();
    expect(screen.queryByText(/No model connected/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Open Providers" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Models" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Providers" }).getAttribute("aria-selected")).toBe("true");
  });

  it("lists what it found in the keychain and says when it couldn't check the rest", async () => {
    const { api } = fakeApi();
    const summary = api.localDataSummary;
    api.localDataSummary = async () => ({ ...(await summary()), keychain: { entries: [], problem: NO_KEYCHAIN } });
    render(<App api={api} />);
    await openSettings("General");
    fireEvent.click(await screen.findByRole("button", { name: "Delete all local data" }));
    expect(await screen.findByText(new RegExp(`Couldn't check all of them. ${NO_KEYCHAIN}`))).toBeTruthy();
    expect(screen.queryByText(/none saved/)).toBeNull();
  });
});

describe("KeychainNotice (#200)", () => {
  afterEach(() => vi.useRealTimers());

  it("says the keychain is locked or not answering after a while, and Retry asks again", async () => {
    vi.useFakeTimers();
    const { api } = fakeApi();
    const answered = await api.checkKeys();
    const checkKeys = vi.fn(async () => answered);
    api.checkKeys = checkKeys;
    const onCatalog = vi.fn();
    render(
      <ToastProvider>
        <KeychainNotice api={api} status={{ state: "checking" }} onCatalog={onCatalog} />
      </ToastProvider>,
    );
    expect(screen.getByText("Checking your system keychain for saved keys…")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    act(() => vi.advanceTimersByTime(KEYCHAIN_SLOW_MS));
    expect(screen.getByText(/locked or not answering/)).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Retry" })));
    expect(checkKeys).toHaveBeenCalledTimes(1);
    expect(onCatalog).toHaveBeenCalledWith(answered);
  });
});

describe("Search opens a message (#1718)", () => {
  const chord = (key: string) => fireEvent.keyDown(window, { key, metaKey: true, ctrlKey: true });
  const say = (id: string, role: "user" | "assistant", text: string): StoredMessage => ({
    id,
    conversation_id: "c1",
    role,
    content: [{ type: "text", text }],
    tool_calls: [],
    tool_call_id: null,
    model: null,
    status: "complete",
    finish_reason: null,
    error: null,
    created_at: 0,
    updated_at: 0,
  });
  const hit = (message_id: string) => ({
    conversation_id: "c1",
    message_id,
    chat_title: "Garden plan",
    project: null,
    from_person: true,
    snippet: "Which tomato varieties?",
    at: 0,
  });

  async function openFromSearch(messageId: string) {
    const { api, convs, msgs } = fakeApi();
    convs.push(conv("c1", "Garden plan", null, 30));
    msgs.set("c1", [say("m1", "user", "What can I grow?"), say("m2", "user", "Which tomato varieties?"), say("m3", "assistant", "Cherry tomato.")]);
    api.searchMessages = async () => ({ messages: [hit(messageId)], files: [], meanings: false });
    render(<App api={api} />);
    await screen.findByTestId("open-search");
    chord("k");
    fireEvent.change(await screen.findByTestId("search-input"), { target: { value: "tomato" } });
    fireEvent.click(await screen.findByRole("option", { name: /Message from You in Garden plan/ }));
  }
  const marked = () => [...document.querySelectorAll('[data-found="true"]')].map((e) => e.getAttribute("data-message-id"));

  it("opens the chat with that message highlighted and a pill; Esc clears both", async () => {
    await openFromSearch("m2");
    await waitFor(() => expect(marked()).toEqual(["m2"]));
    expect(screen.getByTestId("found-pill").textContent).toContain("Found by search: tomato");
    expect(screen.getByText("Showing the message found by search")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(marked()).toEqual([]));
    expect(screen.queryByTestId("found-pill")).toBeNull();
  });

  it("opens from a memory's Why at its message, marked more quietly, with its own pill (ADR-0046)", async () => {
    const { api, convs, msgs } = fakeApi();
    convs.push(conv("c1", "Garden plan", null, 30));
    msgs.set("c1", [say("m1", "user", "What can I grow?"), say("m2", "user", "I only grow cherry tomatoes now."), say("m3", "assistant", "Nice.")]);
    const memory = {
      id: "mem", text: "Grows cherry tomatoes.", kind: "fact" as const, subject: "Garden", scope: "account", scope_label: "Everywhere",
      status: "active" as const, third_party: false, said_by_you: false, kept_by_you: true, source_check: "found" as const, created_by: "model:m@memory-extract-v3",
      valid_from: 0, updated_at: 0,
      source: { kind: "message" as const, title: "Garden plan", at: 0, conversation_id: "c1", message_id: "m2", quote: { text: "only grow cherry tomatoes", start: 2, end: 27 }, gone: false },
    };
    api.getMemory = async () => ({ enabled: true, remember_automatically: false, from_paid_models: false, scopes: [{ scope: "account", label: "Everywhere" }] });
    api.listMemories = async () => ({ items: [memory], total: 1 });
    api.listPendingMemories = async () => [];
    api.listWaitingMap = async () => ({ links: [], merges: [] });
    api.listMemoryEntities = async () => [];
    api.memoryWhy = async () => ({ memory, sources: [memory.source], versions: [] });
    render(<App api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: /^Settings/ }));
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    fireEvent.click(within(nav).getByRole("button", { name: "Memory" }));
    fireEvent.click(await screen.findByRole("button", { name: /Why Almend remembers/ }));
    fireEvent.click(await screen.findByRole("button", { name: /Open in chat/ }));
    await waitFor(() => expect([...document.querySelectorAll('[data-found="memory"]')].map((e) => e.getAttribute("data-message-id"))).toEqual(["m2"]));
    expect(screen.getByTestId("found-pill").textContent).toContain("The words a memory came from");
    expect(screen.getByText("Showing the words a memory came from")).toBeTruthy();
    // Settings has gone, so focus is on the message (#1789).
    expect((document.activeElement as HTMLElement | null)?.getAttribute("data-message-id")).toBe("m2");
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(document.querySelector('[data-found="memory"]')).toBeNull());
    // Clearing the highlight leaves focus where it was, not on the page.
    expect((document.activeElement as HTMLElement | null)?.getAttribute("data-message-id")).toBe("m2");
    expect(document.activeElement?.getAttribute("tabindex")).toBe("-1");
  });

  it("keys that belong to an open menu or dialog don't clear it", async () => {
    await openFromSearch("m2");
    await waitFor(() => expect(marked()).toEqual(["m2"]));
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    document.body.appendChild(menu);
    try {
      fireEvent.keyDown(window, { key: "Escape" });
      fireEvent.keyDown(window, { key: "ArrowDown" });
      expect(marked()).toEqual(["m2"]);
    } finally {
      menu.remove();
    }
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(marked()).toEqual([]));
  });

  it("the pill's × clears it", async () => {
    await openFromSearch("m2");
    await waitFor(() => expect(marked()).toEqual(["m2"]));
    fireEvent.click(screen.getByRole("button", { name: "Clear highlight" }));
    await waitFor(() => expect(marked()).toEqual([]));
    expect(screen.queryByTestId("found-pill")).toBeNull();
  });

  it("scrolling in the messages clears it", async () => {
    await openFromSearch("m2");
    await waitFor(() => expect(marked()).toEqual(["m2"]));
    fireEvent.wheel(screen.getByTestId("messages"));
    await waitFor(() => expect(marked()).toEqual([]));
  });

  it("a click in the messages clears it", async () => {
    await openFromSearch("m2");
    await waitFor(() => expect(marked()).toEqual(["m2"]));
    fireEvent.pointerDown(screen.getByTestId("messages"));
    await waitFor(() => expect(marked()).toEqual([]));
  });

  it("says so, and opens the chat as usual, when the message is no longer in it", async () => {
    await openFromSearch("gone");
    expect(await screen.findByText("That message is no longer in the chat")).toBeTruthy();
    expect(marked()).toEqual([]);
    expect(screen.queryByTestId("found-pill")).toBeNull();
    expect((await screen.findByTestId("titlebar-chat-menu")).textContent).toBe("Garden plan");
  });
});

// Every word the app's frame says by itself (the start notices, the banners above the chat, the
// toasts, the live announcements and the incognito note), pinned on the code before the words moved
// into a catalogue. A reason the backend gives is "It broke." here.
describe("the words of the app's frame", () => {
  const bad = (message = "It broke.") => async (): Promise<never> => {
    throw { code: "failed", message };
  };
  const startedWith = (api: Api, notice: StartNotice) => render(<App api={api} startNotice={notice} />);
  /** The confirm button of a note is held for a moment against a double click. */
  const confirm = async (dialog: HTMLElement, name: string) => {
    const button = within(dialog).getByRole("button", { name }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
  };
  const typeAndSend = async (text: string) => {
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: text } });
    fireEvent.keyDown(box, { key: "Enter" });
  };

  describe("what the start says about the data", () => {
    it("says the data is encrypted", async () => {
      const { api } = fakeApi();
      startedWith(api, { kind: "encrypted" });
      expect(await screen.findByText("Your data is encrypted.")).toBeTruthy();
    });

    it("says what was brought over, in the order chats, models, keys, and that the old copies are untouched", async () => {
      const { api } = fakeApi();
      startedWith(api, { kind: "brought_over", data_files: 2, model_files: 1, keys: 3, skipped: [] });
      expect(
        await screen.findByText(
          "Brought over your chats and settings, your downloaded models, 3 saved keys from the earlier version. The earlier copies are untouched; remove them when you no longer need them.",
        ),
      ).toBeTruthy();
      expect(screen.queryByText(/weren't brought over/)).toBeNull();
    });

    it("one key is '1 saved key', and the keys that could not come over are named", async () => {
      const { api } = fakeApi();
      startedWith(api, { kind: "brought_over", data_files: 0, model_files: 0, keys: 1, skipped: ["OpenAI", "Groq"] });
      expect(
        await screen.findByText(
          "Brought over 1 saved key from the earlier version. The earlier copies are untouched; remove them when you no longer need them.",
        ),
      ).toBeTruthy();
      expect(await screen.findByText("These keys weren't brought over: OpenAI, Groq. Add them again in Settings.")).toBeTruthy();
    });

    it("says encryption failed and that nothing was lost", async () => {
      const { api } = fakeApi();
      startedWith(api, { kind: "not_encrypted", reason: "encryption_failed", details: "x" });
      const banner = await screen.findByTestId("start-notice");
      expect(within(banner).getByText("Almend couldn't encrypt your data, so it is still stored as before. Nothing was lost.")).toBeTruthy();
      fireEvent.click(within(banner).getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByTestId("start-notice")).toBeNull();
    });

    it("says the system's password store could not keep a key", async () => {
      const { api } = fakeApi();
      startedWith(api, { kind: "not_encrypted", reason: "no_password_store", details: "x" });
      const banner = await screen.findByTestId("start-notice");
      expect(within(banner).getByText("Almend couldn't use your system's password store to keep a key, so your data is still stored as before.")).toBeTruthy();
    });
  });

  describe("the banners above the chat", () => {
    it("says chats can't start when the assistant's instructions didn't load, and offers the report", async () => {
      const { api } = fakeApi();
      const info = api.appInfo;
      api.appInfo = async () => ({ ...(await info()), agent_error: "It broke." });
      render(<App api={api} />);
      const banner = await screen.findByTestId("agent-error");
      expect(banner.textContent).toContain(
        "Almend couldn't load its assistant instructions, so chats can't start. Reinstall Almend, or report a problem. (It broke.)",
      );
      expect(within(banner).getByRole("button", { name: "Report a problem" })).toBeTruthy();
    });

    it("says the models couldn't be loaded, with the reason and Retry", async () => {
      const { api } = fakeApi();
      api.listModels = bad();
      render(<App api={api} />);
      const banner = await screen.findByTestId("catalog-error");
      expect(banner.textContent).toContain("Couldn't load your models. It broke.");
      expect(within(banner).getByRole("button", { name: "Retry" })).toBeTruthy();
    });

    it("says another chat is waiting for an approval, and offers to open it", async () => {
      const f = fakeApi();
      render(<App api={f.api} />);
      await screen.findByLabelText("Message");
      act(() =>
        f.approve({
          type: "requested",
          prompt: {
            request_id: "r9",
            scope: "conv:elsewhere",
            capability_id: "mcp.files.write_file",
            title: "Write",
            description: "",
            risk: "low_write",
            policy: "always_ask",
            arguments: {},
            requester: { kind: "model" },
          },
        }),
      );
      const note = await screen.findByText("Another chat is waiting for your approval.");
      expect(within(note.closest("[role='status']") as HTMLElement).getByRole("button", { name: "Open chat" })).toBeTruthy();
    });

    it("says a new version is available, and offers View update and Dismiss", async () => {
      const { api, launch } = fakeApi();
      launch.mode = "self_update";
      launch.result = { status: "available", version: "0.2.0", current: "0.1.0", notes: "", date: null };
      render(<App api={api} />);
      const notice = await screen.findByTestId("update-notice");
      expect(notice.textContent).toContain("Almend 0.2.0 is available.");
      expect(within(notice).getByRole("button", { name: "View update" })).toBeTruthy();
      fireEvent.click(within(notice).getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByTestId("update-notice")).toBeNull();
    });

    it("says what an incognito chat is, in a banner and in the note before the first one", async () => {
      const { api } = fakeApi();
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      const note = await screen.findByRole("alertdialog", { name: "Start an incognito chat?" });
      expect(within(note).getByText("An incognito chat is deleted for good when you open another chat or close Almend: its messages, artifacts, attached files and tool history. There is no Undo.")).toBeTruthy();
      expect(within(note).getByText("While it lasts it doesn't read or add memories, and it isn't searched or synced to your other devices.")).toBeTruthy();
      expect(within(note).getByText("The model and any tool you use still receive what you send, as in any chat.")).toBeTruthy();
      await confirm(note, "Start incognito chat");
      const banner = await screen.findByTestId("incognito-banner");
      expect(banner.getAttribute("aria-label")).toBe("Incognito chat");
      expect(banner.textContent).toBe(
        "Incognito chat. Nothing in it is remembered, searched or synced. It is deleted for good when you open another chat or close Almend.",
      );
    });

    it("the title bar's buttons name what they do", async () => {
      const { api } = fakeApi();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: "Hide sidebar" }));
      expect(screen.getByRole("button", { name: "Show sidebar" })).toBeTruthy();
      expect(await screen.findByText("Dev build")).toBeTruthy();
    });
  });

  describe("what the start of the app says when it fails", () => {
    it("says background jobs could not start", async () => {
      const { api } = fakeApi();
      api.addonsStartJobs = bad();
      render(<App api={api} />);
      expect(await screen.findByText("Background jobs couldn't start. It broke.")).toBeTruthy();
    });

    it("says the add-ons could not be checked", async () => {
      const { api } = fakeApi();
      api.addonsPendingConsent = bad();
      render(<App api={api} />);
      expect(await screen.findByText("Couldn't check your add-ons. It broke.")).toBeTruthy();
    });

    it("says almend:// links can't open in this window", async () => {
      const { api } = fakeApi();
      api.watchAddLinks = bad();
      render(<App api={api} />);
      expect(await screen.findByText("almend:// links can't open in this window. It broke.")).toBeTruthy();
    });

    it("says the link could not be closed, and to restart before opening another", async () => {
      const { api } = fakeApi();
      api.watchAddLinks = async () => ({ repo: "org/Tiny-GGUF", file: null, quant: null, revision: null });
      api.hubResolveLink = async () => {
        throw { code: "model_unavailable", message: "offline in this test" };
      };
      api.addLinkDone = bad();
      render(<App api={api} />);
      await screen.findByText(/A link asked to add this model/);
      fireEvent.click(screen.getByRole("button", { name: "Not now" }));
      expect(await screen.findByText("Couldn't close the link. Restart Almend before opening another one. It broke.")).toBeTruthy();
    });

    it("says the first-run notice could not be saved as read", async () => {
      const { api } = fakeApi();
      api.getTour = bad();
      api.updateSettings = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: "Got it" }));
      expect(await screen.findByText("Couldn't save that you've read the notice. It broke.")).toBeTruthy();
    });

    it("says an incognito chat could not be started", async () => {
      const { api } = fakeApi();
      await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
      api.createConversation = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      expect(await screen.findByText("Couldn't start an incognito chat. It broke.")).toBeTruthy();
    });

    it("says the note before the first incognito chat could not be saved as read, and that it will show again", async () => {
      const { api } = fakeApi();
      api.updateSettings = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByTestId("new-incognito-chat"));
      const note = await screen.findByRole("alertdialog", { name: "Start an incognito chat?" });
      await confirm(note, "Start incognito chat");
      expect(await screen.findByText("Couldn't save that you've read the note, so it will show again. It broke.")).toBeTruthy();
    });
  });

  describe("what a chat says when what it needs can't be read", () => {
    it("says the thinking level could not be read", async () => {
      const { api } = fakeApi();
      const c = await api.createConversation();
      api.getChatThinking = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: c.title }));
      expect(await screen.findByText("Couldn't read this chat's thinking level. It broke.")).toBeTruthy();
    });

    it("says the skill could not be read", async () => {
      const { api } = fakeApi();
      const c = await api.createConversation();
      api.getChatSkill = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: c.title }));
      expect(await screen.findByText("Couldn't read this chat's skill. It broke.")).toBeTruthy();
    });

    it("says which skills wrote the answers could not be read", async () => {
      const { api } = fakeApi();
      const c = await api.createConversation();
      api.listAnswerSkills = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: c.title }));
      expect(await screen.findByText("Couldn't read which skills wrote these answers. It broke.")).toBeTruthy();
    });

    it("says the skills could not be loaded", async () => {
      const { api } = fakeApi();
      const c = await api.createConversation();
      render(<App api={api} />);
      await screen.findByRole("button", { name: c.title });
      await openSettings("General");
      api.listSkills = bad();
      fireEvent.click(screen.getByRole("button", { name: c.title }));
      expect(await screen.findByText("Couldn't load the skills. It broke.")).toBeTruthy();
    });

    it("says a chat's saved answer could not be loaded once it finishes", async () => {
      const { api, emit } = fakeApi();
      render(<App api={api} />);
      await typeAndSend("Hello");
      await screen.findByRole("button", { name: "Stop answer" });
      api.listMessages = bad();
      act(() => {
        emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hi" });
        emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage: { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 } });
      });
      expect(
        await screen.findByText("Couldn't load the saved answer, so what you see may be incomplete. Open the chat again. It broke."),
      ).toBeTruthy();
    });

    it("says an artifact that can't be read is not loaded, by its name", async () => {
      const { api, emit, artifacts } = fakeApi();
      api.getArtifact = bad("It can't be read.");
      render(<App api={api} />);
      await typeAndSend("Make an HTML artifact");
      await screen.findByRole("button", { name: "Stop answer" });
      artifacts.push({
        id: "art-1",
        conversation_id: "id-1",
        artifact_type: { kind: "html" },
        title: "Garden plan",
        versions: [{ n: 1, content: "<h1>One</h1>", author: "model", parent_n: null, message_id: "id-3", created_at: "2026-11-24T10:00:00Z", model: "local:dev-fake" }],
      });
      act(() => {
        emit({ type: "tool_call_started", message_id: "id-3", call_id: "c1", name: "artifact_create", arguments: {} });
        emit({ type: "tool_call_finished", message_id: "id-3", call_id: "c1", is_error: false, summary: JSON.stringify({ ok: true, id: "art-1", title: "Garden plan", version: 1 }), failure: null });
        emit({ type: "artifact_changed", message_id: "id-3", conversation_id: "id-1", artifact_id: "art-1", title: "Garden plan", version: 1 });
      });
      expect(await screen.findByText("“Garden plan” couldn't be loaded. It can't be read.")).toBeTruthy();
    });
  });
});

// The announcements and toasts of the chat and project actions, pinned on the code before the
// words moved into a catalogue.
describe("the words of the app's announcements and toasts", () => {
  const bad = (message = "It broke.") => async (): Promise<never> => {
    throw { code: "failed", message };
  };
  const typeAndSend = async (text: string) => {
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: text } });
    fireEvent.keyDown(box, { key: "Enter" });
  };
  const usage = { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 };
  const withLevels = (api: Api) => {
    const list = api.listModels;
    api.listModels = async () => {
      const c = await list();
      return {
        ...c,
        models: [
          ...c.models.map((m) => (m.model_ref === "local:dev-fake" ? { ...m, thinking_levels: ["off", "low", "high"] as ThinkingLevel[] } : m)),
          { model_ref: "local:other", label: "Other", source: "dev" as const, capabilities: ["chat" as const], available: true, note: null, thinking_levels: [], thinking_always_on: false },
          { model_ref: "local:deep", label: "Deep", source: "dev" as const, capabilities: ["chat" as const], available: true, note: null, thinking_levels: ["medium", "high"] as ThinkingLevel[], thinking_always_on: false },
        ],
      };
    };
  };
  const openMenuOf = async (name: RegExp | string) => {
    const trigger = await screen.findByRole("button", { name });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    return screen.findByRole("menu");
  };

  describe("what the answer's end announces", () => {
    it("says the answer is complete", async () => {
      const { api, emit } = fakeApi();
      render(<App api={api} />);
      await typeAndSend("Hello");
      await screen.findByRole("button", { name: "Stop answer" });
      act(() => {
        emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hi" });
        emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage });
      });
      expect(await screen.findByText("Answer complete")).toBeTruthy();
    });

    it("says the answer was stopped", async () => {
      const { api, emit } = fakeApi();
      render(<App api={api} />);
      await typeAndSend("Hello");
      await screen.findByRole("button", { name: "Stop answer" });
      act(() => {
        emit({ type: "done", message_id: "id-3", finish_reason: "cancelled", usage });
      });
      expect(await screen.findByText("Answer stopped")).toBeTruthy();
    });

    it("says the answer failed", async () => {
      const { api, emit } = fakeApi();
      render(<App api={api} />);
      await typeAndSend("Hello");
      await screen.findByRole("button", { name: "Stop answer" });
      act(() => {
        emit({ type: "error", message_id: "id-3", message: "The model failed.", recovery: [] });
      });
      expect(await screen.findByText("Answer failed")).toBeTruthy();
    });

    it("says a tool call needs checking, and what was marked when it is", async () => {
      const f = fakeApi();
      await f.api.createConversation();
      f.unknowns.push({ key: "k1", capability_id: "mcp.mail.send", arguments: { to: "pat@example.com" }, error: "interrupted", updated_at_ms: 1 });
      render(<App api={f.api} />);
      expect(await screen.findByText("A tool call needs checking: did it go through?")).toBeTruthy();
      fireEvent.click(await screen.findByRole("button", { name: "It didn't happen" }));
      expect(await screen.findByText("Marked as not done; it can run again")).toBeTruthy();
    });

    it("says what was marked when a tool call did go through", async () => {
      const f = fakeApi();
      await f.api.createConversation();
      f.unknowns.push({ key: "k1", capability_id: "mcp.mail.send", arguments: { to: "pat@example.com" }, error: "interrupted", updated_at_ms: 1 });
      render(<App api={f.api} />);
      await screen.findByText("Did this go through?");
      fireEvent.click(screen.getByRole("button", { name: /^It (went through|happened)/ }));
      expect(await screen.findByText("Marked as done")).toBeTruthy();
    });

    it("says a tool server could not be resolved, with the reason", async () => {
      const f = fakeApi();
      await f.api.createConversation();
      f.unknowns.push({ key: "k1", capability_id: "mcp.mail.send", arguments: {}, error: "interrupted", updated_at_ms: 1 });
      f.api.resolveUnknownOutcome = bad();
      render(<App api={f.api} />);
      fireEvent.click(await screen.findByRole("button", { name: "It didn't happen" }));
      expect(await screen.findByText("It broke.")).toBeTruthy();
    });
  });

  describe("the model and the thinking level", () => {
    it("announces the model a chat was switched to", async () => {
      const { api } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const menu = await openMenuOf(/^Model for this chat:/);
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /Other/ }));
      expect(await screen.findByText("Switched this chat to On this device · Other.")).toBeTruthy();
    });

    it("announces the thinking level a person picked, and when it applies", async () => {
      const { api } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const menu = await openMenuOf(/^Thinking level, /);
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Low/ }));
      expect(await screen.findByText("Thinking level: Low. It applies from the next answer.")).toBeTruthy();
      const again = await openMenuOf(/^Thinking level, /);
      fireEvent.click(within(again).getByRole("menuitemradio", { name: /^Auto/ }));
      expect(await screen.findByText("Thinking level: Auto. It applies from the next answer.")).toBeTruthy();
    });

    it("says the thinking level could not be saved", async () => {
      const { api } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      api.setChatThinking = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const menu = await openMenuOf(/^Thinking level, /);
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^Low/ }));
      expect(await screen.findByText("Couldn't save the thinking level. It broke.")).toBeTruthy();
    });

    it("says the thinking level could not be reset", async () => {
      const { api } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      api.getChatThinking = async () => {
        throw { code: "thinking_unreadable", message: "It isn't known.", recovery: [] };
      };
      api.setChatThinking = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      fireEvent.click(await screen.findByRole("button", { name: "Reset to Auto" }));
      expect(await screen.findByText("Couldn't reset the thinking level. It broke.")).toBeTruthy();
    });

    it("says a level the new model doesn't have was dropped, with the model's name", async () => {
      const { api, chatThinking } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:dev-fake");
      chatThinking.set(conv.id, "low");
      api.setChatModel = async (cid) => {
        chatThinking.set(cid, null);
        return { grants_reset: true, thinking_dropped: "low" };
      };
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      await screen.findByRole("button", { name: "Thinking level, Low" });
      const menu = await openMenuOf(/^Model for this chat:/);
      fireEvent.click(within(menu).getByRole("menuitemradio", { name: /Deep/ }));
      expect(await screen.findByText("Low thinking isn't available for On this device · Deep. Using Auto.")).toBeTruthy();
      expect(await screen.findByText("Allowed tools were reset because the model changed")).toBeTruthy();
    });

    it("says which model now answers new chats, and which one runs background jobs", async () => {
      const { api } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:other");
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const menu = await openMenuOf(/^Model for this chat:/);
      const forNew = within(menu).getByRole("menuitem", { name: /^Use .* for new chats$/ });
      forNew.focus();
      fireEvent.keyDown(forNew, { key: "Enter" });
      expect(await screen.findByText("Now used for new chats")).toBeTruthy();
      const again = await openMenuOf(/^Model for this chat:/);
      const forJobs = within(again).getByRole("menuitem", { name: /^Use .* for background jobs$/ });
      forJobs.focus();
      fireEvent.keyDown(forJobs, { key: "Enter" });
      expect(await screen.findByText("Now used for background jobs")).toBeTruthy();
    });

    it("says the model for new chats and for background jobs could not be changed", async () => {
      const { api } = fakeApi();
      withLevels(api);
      const conv = await api.createConversation(null);
      await api.setChatModel(conv.id, "local:other");
      api.updateSettings = bad();
      render(<App api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: conv.title }));
      const menu = await openMenuOf(/^Model for this chat:/);
      const forNew = within(menu).getByRole("menuitem", { name: /^Use .* for new chats$/ });
      forNew.focus();
      fireEvent.keyDown(forNew, { key: "Enter" });
      expect(await screen.findByText("Couldn't change the model for new chats. It broke.")).toBeTruthy();
      const again = await openMenuOf(/^Model for this chat:/);
      const forJobs = within(again).getByRole("menuitem", { name: /^Use .* for background jobs$/ });
      forJobs.focus();
      fireEvent.keyDown(forJobs, { key: "Enter" });
      expect(await screen.findByText("Couldn't change the model for background jobs. It broke.")).toBeTruthy();
    });
  });

  describe("chats", () => {
    it("says a chat could not be deleted, and that an incognito chat was deleted for good", async () => {
      const { api, convs } = fakeApi();
      convs.push({ id: "c1", title: "Draft", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
      api.deleteConversation = bad();
      render(<App api={api} />);
      await chatMenuItem("Draft", "Delete");
      expect(await screen.findByText("Couldn't delete the chat. It broke.")).toBeTruthy();
    });

    it("says an incognito chat is deleted for good", async () => {
      const { api, convs } = fakeApi();
      convs.push({ id: "c1", title: "Secret", model: null, project_id: null, incognito: true, created_at: 0, updated_at: 0 });
      render(<App api={api} />);
      await chatMenuItem("Secret", "Delete");
      expect(await screen.findByText("Deleted the incognito chat for good")).toBeTruthy();
    });

    it("says a deleted chat could not be restored", async () => {
      const { api, convs } = fakeApi();
      convs.push({ id: "c1", title: "Draft", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
      api.restoreConversation = bad();
      render(<App api={api} />);
      await chatMenuItem("Draft", "Delete");
      fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
      expect(await screen.findByText("Couldn't restore the chat. It broke.")).toBeTruthy();
    });

    it("says a pin or an unpin could not be done, by the chat's name", async () => {
      const { api, convs, project } = fakeApi();
      convs.push({ id: "c1", title: "Draft", model: null, project_id: null, incognito: false, created_at: 30, updated_at: 30 });
      project.failPin = true;
      render(<App api={api} />);
      await chatMenuItem("Draft", "Pin");
      expect(await screen.findByText("Couldn't pin “Draft”. Could not read or write local data.")).toBeTruthy();
    });

    it("says a chat could not be started in a project", async () => {
      const { api, projects } = fakeApi();
      projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
      api.createConversation = bad();
      render(<App api={api} />);
      await openProject("Thesis");
      const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
      fireEvent.change(box, { target: { value: "Start" } });
      fireEvent.keyDown(box, { key: "Enter" });
      expect(await screen.findByText("Couldn't start the chat. It broke.")).toBeTruthy();
    });

    it("says a chat could not be moved, and could not be moved back", async () => {
      const f = fakeApi();
      f.projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
      f.convs.push({ id: "c1", title: "Loose chat", model: null, project_id: null, incognito: false, created_at: 0, updated_at: 0 });
      render(<App api={f.api} />);
      await screen.findByText("Loose chat", { selector: ".titlebar-title .chat-path-text" });
      const move = async (name: string) => {
        const trigger = await screen.findByTestId("titlebar-chat-menu");
        trigger.focus();
        fireEvent.keyDown(trigger, { key: "Enter" });
        await screen.findByRole("menu");
        const sub = await screen.findByRole("menuitem", { name: /^Move to project/ }, { timeout: 4_000 });
        sub.focus();
        await waitFor(
          () => {
            if (sub.getAttribute("aria-expanded") !== "true") fireEvent.keyDown(sub, { key: "ArrowRight" });
            expect(sub.getAttribute("aria-expanded")).toBe("true");
          },
          { timeout: 4_000 },
        );
        fireEvent.click(await screen.findByRole("menuitemradio", { name }));
      };
      const real = f.api.moveConversation;
      f.api.moveConversation = bad();
      await move("Thesis");
      expect(await screen.findByText("Couldn't move the chat. It broke.")).toBeTruthy();
      f.api.moveConversation = real;
      await move("Thesis");
      await screen.findByText("Moved to “Thesis”");
      f.api.moveConversation = bad();
      fireEvent.click(screen.getByRole("button", { name: "Undo" }));
      expect(await screen.findByText("Couldn't move the chat back. It broke.")).toBeTruthy();
    });

    it("says where a chat was saved, with the file name and artifact notes", async () => {
      const { api } = fakeApi();
      await api.createConversation();
      let answer: ChatExportResult = { status: "saved", place: null, made_safe: false, skipped: 0 };
      api.exportChat = async () => answer;
      render(<App api={api} />);
      await chatMenuItem("New chat", "Export chat…");
      expect(await screen.findByText("Saved “New chat” in the folder you chose")).toBeTruthy();
      answer = { status: "saved", place: "Desktop", made_safe: true, skipped: 1 };
      await chatMenuItem("New chat", "Export chat…");
      expect(
        await screen.findByText(
          "Saved “New chat” in Desktop. A file name was changed to be safe. 1 artifact wasn't exported: a file in them can't be saved or read. chat.md lists it.",
        ),
      ).toBeTruthy();
      answer = { status: "saved", place: "Desktop", made_safe: false, skipped: 3 };
      await chatMenuItem("New chat", "Export chat…");
      expect(
        await screen.findByText(
          "Saved “New chat” in Desktop. 3 artifacts weren't exported: a file in them can't be saved or read. chat.md lists them.",
        ),
      ).toBeTruthy();
    });

    it("says the last answer was copied", async () => {
      const { api, emit } = fakeApi();
      const written: string[] = [];
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => void written.push(t) } });
      render(<App api={api} />);
      await typeAndSend("Hello");
      await screen.findByRole("button", { name: "Stop answer" });
      act(() => {
        emit({ type: "text_delta", message_id: "id-3", offset: 0, text: "Hi there" });
        emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage });
      });
      await screen.findByText("Answer complete");
      fireEvent.keyDown(window, { key: "C", ctrlKey: true, metaKey: true, shiftKey: true });
      expect(await screen.findByText("Answer copied")).toBeTruthy();
      expect(written.length).toBe(1);
    });
  });

  describe("projects", () => {
    it("says a project could not be deleted, and how many chats went with it", async () => {
      const f = fakeApi();
      f.projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
      f.convs.push({ id: "c1", title: "Notes", model: null, project_id: "p1", incognito: false, created_at: 0, updated_at: 0 });
      f.convs.push({ id: "c2", title: "Ideas", model: null, project_id: "p1", incognito: false, created_at: 0, updated_at: 0 });
      const real = f.api.deleteProject;
      f.api.deleteProject = bad();
      render(<App api={f.api} />);
      await openProject("Thesis");
      await openProjectSettings();
      fireEvent.click(screen.getByRole("button", { name: "Delete project" }));
      expect(await screen.findByText("Couldn't delete the project. It broke.")).toBeTruthy();
      f.api.deleteProject = real;
      fireEvent.click(screen.getByRole("button", { name: "Delete project" }));
      expect(await screen.findByText("Deleted “Thesis” and its 2 chats")).toBeTruthy();
    });

    it("says a project with one chat, and a project with none, was deleted", async () => {
      const f = fakeApi();
      f.projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
      f.convs.push({ id: "c1", title: "Notes", model: null, project_id: "p1", incognito: false, created_at: 0, updated_at: 0 });
      render(<App api={f.api} />);
      await openProject("Thesis");
      await openProjectSettings();
      fireEvent.click(screen.getByRole("button", { name: "Delete project" }));
      expect(await screen.findByText("Deleted “Thesis” and its chat")).toBeTruthy();
    });

    it("says a project page can't load, or that the project was deleted", async () => {
      const f = fakeApi();
      render(<App api={f.api} />);
      const create = async (name: string) => {
        fireEvent.click(await screen.findByTestId("open-projects"));
        fireEvent.click((await screen.findAllByRole("button", { name: "New project" }))[0]!);
        fireEvent.change(await screen.findByLabelText("Name"), { target: { value: name } });
        fireEvent.click(screen.getByRole("button", { name: "Create project" }));
      };
      f.api.listProjects = async () => [];
      await create("Atlas");
      expect(await screen.findByText("This project was deleted.")).toBeTruthy();
      f.api.listProjects = bad();
      fireEvent.click(await screen.findByTestId("open-projects"));
      await create("Borealis");
      expect(await screen.findByText("Couldn't load the project. It broke.")).toBeTruthy();
      expect(screen.getByRole("region", { name: "Project" })).toBeTruthy();
      expect(within(screen.getByRole("region", { name: "Project" })).getByRole("button", { name: "Retry" })).toBeTruthy();
    });
  });
});

describe("the words of the app's title bar and artifact restore", () => {
  it("names the page in the title bar", async () => {
    const f = fakeApi();
    f.projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
    render(<App api={f.api} />);
    const title = () => document.querySelector(".titlebar-title")?.textContent;
    fireEvent.click(await screen.findByRole("button", { name: /^Settings/ }));
    await waitFor(() => expect(title()).toBe("Settings"));
    fireEvent.click(await screen.findByTestId("open-projects"));
    await waitFor(() => expect(title()).toBe("Projects"));
    fireEvent.click(await screen.findByTestId("open-artifacts"));
    await waitFor(() => expect(title()).toBe("Artifacts"));
    fireEvent.click(await screen.findByTestId("open-projects"));
    fireEvent.click((await screen.findAllByRole("button", { name: "New project" }))[0]!);
    await waitFor(() => expect(title()).toBe("New project"));
    fireEvent.click(await screen.findByTestId("open-projects"));
    await openProject("Thesis");
    await openProjectSettings();
    await waitFor(() => expect(title()).toBe("Thesis / Project settings"));
  });

  it("says which version a restore made", async () => {
    const { api, emit, artifacts } = fakeApi();
    shown.opts = null;
    render(<App api={api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Make an HTML artifact" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    artifacts.push({
      id: "art-1",
      conversation_id: "id-1",
      artifact_type: { kind: "html" },
      title: "Fake artifact",
      versions: [{ n: 1, content: "<h1>One</h1>", author: "model", parent_n: null, message_id: "id-3", created_at: "2026-11-24T10:00:00Z", model: "local:dev-fake" }],
    });
    act(() => {
      emit({ type: "artifact_changed", message_id: "id-3", conversation_id: "id-1", artifact_id: "art-1", title: "Fake artifact", version: 1 });
    });
    await waitFor(() => expect(shown.opts).not.toBeNull());
    act(() => (shown.opts as unknown as { onRestore: (id: string, n: number) => void }).onRestore("art-1", 1));
    expect(await screen.findByText("Restored v1 as v2")).toBeTruthy();
  });
});

describe("the rest of the app's toasts", () => {
  const bad = (message = "It broke.") => async (): Promise<never> => {
    throw { code: "failed", message };
  };

  it("says an approval expired, so the tool didn't run", async () => {
    const f = fakeApi();
    const c = await f.api.createConversation();
    render(<App api={f.api} />);
    await screen.findByRole("button", { name: "New chat" });
    act(() =>
      f.approve({
        type: "requested",
        prompt: { request_id: "r2", scope: `conv:${c.id}`, capability_id: "mcp.files.write_file", title: "Write", description: "", risk: "low_write", policy: "always_ask", arguments: {}, requester: { kind: "model" } },
      }),
    );
    await screen.findByTestId("approval-card");
    act(() => f.approve({ type: "resolved", request_id: "r2", expired: true }));
    expect(await screen.findByText("An approval request expired, so the tool didn't run")).toBeTruthy();
  });

  it("says an incognito chat could not be deleted, with the reason", async () => {
    const { api } = fakeApi();
    await api.updateSettings({ ...(await api.getSettings()), incognito_intro_seen: true });
    render(<App api={api} />);
    fireEvent.click(await screen.findByTestId("new-incognito-chat"));
    await screen.findByTestId("incognito-banner");
    api.discardIncognitoChat = bad();
    fireEvent.click(screen.getByTestId("new-chat"));
    expect(await screen.findByText("Couldn't delete the incognito chat. It broke.")).toBeTruthy();
  });

  it("says a deleted project could not be restored, with the reason", async () => {
    const { api, projects } = fakeApi();
    projects.push({ id: "p1", name: "Thesis", instructions: "", created_at: 0, updated_at: 0 });
    api.restoreProject = bad();
    render(<App api={api} />);
    await openProject("Thesis");
    await openProjectSettings();
    fireEvent.click(screen.getByRole("button", { name: "Delete project" }));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Couldn't restore the project. It broke.")).toBeTruthy();
  });

  it("names an artifact that can't be loaded 'An artifact' when the list doesn't have it", async () => {
    const { api, emit } = fakeApi();
    api.getArtifact = bad("It can't be read.");
    render(<App api={api} />);
    const box = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Make an HTML artifact" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByRole("button", { name: "Stop answer" });
    act(() => {
      emit({ type: "tool_call_started", message_id: "id-3", call_id: "c1", name: "artifact_create", arguments: {} });
      emit({ type: "tool_call_finished", message_id: "id-3", call_id: "c1", is_error: false, summary: JSON.stringify({ ok: true, id: "gone", title: "Gone", version: 1 }), failure: null });
      emit({ type: "artifact_changed", message_id: "id-3", conversation_id: "id-1", artifact_id: "gone", title: "Gone", version: 1 });
    });
    expect(await screen.findByText("“An artifact” couldn't be loaded. It can't be read.")).toBeTruthy();
  });
});

describe("the chat follows what is written (#2050)", () => {
  const usage = { input_tokens: 1, output_tokens: 1, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0, prompt_ms: 0, gen_ms: 0 };
  const VIEW = 400;

  /**
   * jsdom has no layout: the list is as high as its text asks for (a tool card counts as 600), the view is 400 high, and
   * a position (set by the app or by the test) is kept as it is.
   */
  function layout(list: HTMLElement) {
    let top = 0;
    Object.defineProperty(list, "scrollHeight", { configurable: true, get: () => 300 + (list.textContent ?? "").length * 3 + list.querySelectorAll('[data-testid="tool-call-card"]').length * 600 });
    Object.defineProperty(list, "clientHeight", { configurable: true, get: () => VIEW });
    Object.defineProperty(list, "scrollTop", {
      configurable: true,
      get: () => top,
      // A browser keeps the position inside the list.
      set: (v: number) => {
        top = Math.max(0, Math.min(v, list.scrollHeight - VIEW));
      },
    });
    return {
      /** The scroll position that shows the last line. */
      bottom: () => list.scrollHeight - VIEW,
      at: () => top,
      /** The view is moved to `v` and the browser has not reported the scroll yet. */
      nudge: (v: number) => {
        top = Math.max(0, Math.min(v, list.scrollHeight - VIEW));
      },
      /** The person scrolls to `v`. */
      scrollTo: (v: number) => {
        top = Math.max(0, Math.min(v, list.scrollHeight - VIEW));
        fireEvent.scroll(list);
      },
    };
  }

  /** A ResizeObserver the test can fire: the list grew without the app rendering. */
  const watchers: (() => void)[] = [];
  beforeEach(() => {
    watchers.length = 0;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly cb: () => void) {}
        observe() {
          watchers.push(this.cb);
        }
        unobserve() {}
        disconnect() {}
      },
    );
  });
  afterEach(() => vi.unstubAllGlobals());

  async function started() {
    const { api, emit, msgs } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    const view = layout(screen.getByTestId("messages"));
    let written = 0;
    /** The model writes `n` more characters. */
    const write = (n: number) => {
      act(() => emit({ type: "text_delta", message_id: "id-3", offset: written, text: "x".repeat(n) }));
      written += n;
    };
    const finish = async () => {
      const answer = [...msgs.values()][0]!.at(-1)!;
      answer.content = [{ type: "text", text: "x".repeat(written) }];
      answer.status = "complete";
      act(() => emit({ type: "done", message_id: "id-3", finish_reason: "stop", usage }));
      await act(async () => {});
    };
    return { view, write, finish, box };
  }

  it("keeps showing the last line while a long piece arrives at once", async () => {
    const { view, write } = await started();
    view.scrollTo(Math.max(0, view.bottom()));
    write(600);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
    write(900);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
  });

  it("stops following when the person scrolls up to read, and follows again at the bottom", async () => {
    const { view, write } = await started();
    write(600);
    view.scrollTo(0);
    write(600);
    expect(view.at()).toBe(0);
    write(600);
    expect(view.at()).toBe(0);
    view.scrollTo(view.bottom() - 20);
    write(600);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
  });

  it("jumps to the last line when a message is sent, even from far up", async () => {
    const { view, write, finish, box } = await started();
    write(900);
    await finish();
    view.scrollTo(0);
    fireEvent.change(box, { target: { value: "and then?" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(screen.getAllByTestId("message-user")).toHaveLength(2));
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
  });

  it("a slow scroll up, even a few pixels, is not pulled back by the next words", async () => {
    const { view, write } = await started();
    write(600);
    const y = view.bottom() - 30;
    view.scrollTo(y);
    write(40);
    expect(view.at()).toBe(y);
    write(600);
    expect(view.at()).toBe(y);
    // The bottom again: following resumes.
    view.scrollTo(view.bottom());
    write(40);
    expect(view.at()).toBe(view.bottom());
  });

  it("a move up that the scroll event has not reported yet is not undone by the next words", async () => {
    const { view, write } = await started();
    write(600);
    const y = view.bottom() - 30;
    view.nudge(y);
    write(40);
    expect(view.at()).toBe(y);
    view.scrollTo(y);
    write(40);
    expect(view.at()).toBe(y);
  });

  it("a wheel turned up stops following before the view has moved", async () => {
    const { view, write } = await started();
    write(600);
    fireEvent.wheel(screen.getByTestId("messages"), { deltaY: -3 });
    write(600);
    expect(view.at()).toBeLessThan(view.bottom());
  });

  it("a wheel turned up with nothing above to scroll to (early in a stream) does not stop following", async () => {
    const { view, write } = await started();
    write(10);
    // The list has no overflow yet: as high as its view, nothing above to scroll to.
    const list = screen.getByTestId("messages");
    const tall = Object.getOwnPropertyDescriptor(list, "scrollHeight")!.get!;
    let short = true;
    Object.defineProperty(list, "scrollHeight", { configurable: true, get: () => (short ? VIEW : tall()) });
    view.scrollTo(0);
    fireEvent.wheel(list, { deltaY: -3 });
    short = false;
    write(600);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
    write(600);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
  });

  it("a wheel turned up over a code block that scrolls by itself does not stop following", async () => {
    const { view, write } = await started();
    write(900);
    expect(view.at()).toBeGreaterThan(0);
    const code = document.createElement("pre");
    code.style.overflowY = "auto";
    Object.defineProperty(code, "scrollHeight", { configurable: true, get: () => 500 });
    Object.defineProperty(code, "clientHeight", { configurable: true, get: () => 100 });
    screen.getByTestId("messages").firstElementChild!.appendChild(code);
    fireEvent.wheel(code, { deltaY: -3 });
    write(600);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
    // Over the text around it, the same wheel does stop it.
    fireEvent.wheel(screen.getByTestId("messages"), { deltaY: -3 });
    write(600);
    expect(view.at()).toBeLessThan(view.bottom());
  });

  it("a chat opened at a message found by search stays there while the person types", async () => {
    const { api, convs, msgs } = fakeApi();
    const say = (id: string, role: "user" | "assistant", text: string): StoredMessage => ({
      id,
      conversation_id: "c1",
      role,
      content: [{ type: "text", text }],
      tool_calls: [],
      tool_call_id: null,
      model: null,
      status: "complete",
      finish_reason: null,
      error: null,
      created_at: 0,
      updated_at: 0,
    });
    convs.push(conv("c1", "Garden plan", null, 30));
    msgs.set("c1", [say("m1", "user", "What can I grow?"), say("m2", "user", "Which tomato varieties?"), say("m3", "assistant", "x".repeat(3000))]);
    api.searchMessages = async () => ({
      messages: [{ conversation_id: "c1", message_id: "m2", chat_title: "Garden plan", project: null, from_person: true, snippet: "Which tomato varieties?", at: 0 }],
      files: [],
      meanings: false,
    });
    render(<App api={api} />);
    const view = layout(await screen.findByTestId("messages"));
    await screen.findByTestId("open-search");
    fireEvent.keyDown(window, { key: "k", metaKey: true, ctrlKey: true });
    fireEvent.change(await screen.findByTestId("search-input"), { target: { value: "tomato" } });
    fireEvent.click(await screen.findByRole("option", { name: /Message from You in Garden plan/ }));
    await screen.findByTestId("found-pill");
    const there = view.at();
    expect(there).toBeLessThan(view.bottom());
    fireEvent.change(screen.getByLabelText("Message"), { target: { value: "and another thing" } });
    expect(view.at()).toBe(there);
  });

  it("follows content that grows without a render, such as an image that loads", async () => {
    const { view, write } = await started();
    write(600);
    const list = screen.getByTestId("messages");
    const extra = document.createElement("div");
    extra.textContent = "x".repeat(900);
    list.firstElementChild!.appendChild(extra);
    expect(view.at()).toBeLessThan(view.bottom());
    act(() => watchers.forEach((w) => w()));
    expect(view.at()).toBe(view.bottom());
    view.scrollTo(0);
    extra.textContent = "x".repeat(1800);
    act(() => watchers.forEach((w) => w()));
    expect(view.at()).toBe(0);
  });

  it("opens a chat, and switches to another, at its last line", async () => {
    const { api, convs, msgs } = fakeApi();
    const base = { tool_call_id: null, model: "local:dev-fake", status: "complete" as const, error: null, tool_calls: [], created_at: 1, updated_at: 1, finish_reason: null };
    const talk = (id: string, answer: string) => [
      { ...base, id: `${id}-u`, conversation_id: id, role: "user" as const, content: [{ type: "text" as const, text: "question" }] },
      { ...base, id: `${id}-a`, conversation_id: id, role: "assistant" as const, content: [{ type: "text" as const, text: answer }], finish_reason: "stop" as const },
    ];
    convs.push(conv("c1", "Long chat", null, 30), conv("c2", "Short chat", null, 20));
    msgs.set("c1", talk("c1", "x".repeat(2000)));
    msgs.set("c2", talk("c2", "short"));
    render(<App api={api} />);
    const view = layout(await screen.findByTestId("messages"));
    // A chat is listed in the sidebar (and maybe elsewhere): the first entry opens it.
    const open = async (title: string) => fireEvent.click((await screen.findAllByText(title))[0]!);
    await open("Long chat");
    await screen.findAllByTestId("message-assistant");
    expect(view.bottom()).toBeGreaterThan(1000);
    expect(view.at()).toBe(view.bottom());
    // The reader goes up, leaves for another chat, and comes back: the chat opens at its end.
    view.scrollTo(0);
    await open("Short chat");
    await waitFor(() => expect(screen.getByTestId("message-assistant").textContent).toContain("short"));
    await open("Long chat");
    await waitFor(() => expect(screen.getByTestId("message-assistant").textContent).toContain("xxxx"));
    expect(view.at()).toBe(view.bottom());
  });

  describe("Jump to latest", () => {
    const jump = () => screen.queryByRole("button", { name: "Jump to latest" });

    it("is not there while the reader is at the bottom, or within 80 px of it", async () => {
      const { view, write } = await started();
      write(600);
      expect(jump()).toBeNull();
      view.scrollTo(view.bottom() - 60);
      expect(jump()).toBeNull();
    });

    it("shows when the reader is more than 80 px above the last line, and goes when they are near it again", async () => {
      const { view, write } = await started();
      write(600);
      view.scrollTo(view.bottom() - 200);
      expect(jump()).not.toBeNull();
      write(300);
      expect(jump()).not.toBeNull();
      view.scrollTo(view.bottom() - 40);
      expect(jump()).toBeNull();
    });

    it("shows in a finished chat opened away from its end", async () => {
      const { view, write, finish } = await started();
      write(900);
      await finish();
      view.scrollTo(0);
      expect(jump()).not.toBeNull();
    });

    it("comes after the messages and before the message box, so Tab meets it in reading order", async () => {
      const { view, write, box } = await started();
      write(900);
      view.scrollTo(0);
      const button = jump()!;
      expect(screen.getByTestId("messages").compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(button.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("does not take focus when it appears", async () => {
      const { view, write, box } = await started();
      write(900);
      box.focus();
      view.scrollTo(0);
      expect(jump()).not.toBeNull();
      expect(document.activeElement).toBe(box);
    });

    it("goes to the last line at once, follows again, and moves focus to the message box", async () => {
      const { view, write } = await started();
      write(900);
      view.scrollTo(0);
      const smooth = vi.fn();
      screen.getByTestId("messages").scrollTo = smooth;
      fireEvent.click(jump()!);
      expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
      expect(smooth).not.toHaveBeenCalled();
      expect(jump()).toBeNull();
      expect(document.activeElement).toBe(screen.getByLabelText("Message"));
      write(600);
      expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
    });

    it("is reached and used with the keyboard", async () => {
      const { view, write } = await started();
      write(900);
      view.scrollTo(0);
      const button = jump()!;
      button.focus();
      expect(document.activeElement).toBe(button);
      fireEvent.click(button);
      expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
      expect(document.activeElement).toBe(screen.getByLabelText("Message"));
    });

    it("is not shown in an empty chat (the first-run card is all there is)", async () => {
      const { api } = fakeApi();
      render(<App api={api} />);
      await screen.findByLabelText("Message");
      expect(jump()).toBeNull();
    });
  });

  it("Jump to latest with no message box to use (no model chosen) keeps focus in the messages", async () => {
    const { api, convs, msgs } = fakeApi();
    await api.updateSettings({ slots: {}, telemetry_enabled: false, ai_notice_seen: true });
    const list = api.listModels;
    api.listModels = async () => {
      const c = await list();
      const other = { model_ref: "local:m1", label: "Tiny Model · Q4_K_M", source: "local" as const, capabilities: ["chat" as const], available: true, note: null, thinking_levels: [], thinking_always_on: false };
      return { ...c, models: [...c.models, other] };
    };
    const base = { tool_call_id: null, model: "local:dev-fake", status: "complete" as const, error: null, tool_calls: [], created_at: 1, updated_at: 1 };
    convs.push(conv("c1", "Long chat", null, 30));
    msgs.set("c1", [
      { ...base, id: "u", conversation_id: "c1", role: "user" as const, content: [{ type: "text" as const, text: "question" }], finish_reason: null },
      { ...base, id: "a", conversation_id: "c1", role: "assistant" as const, content: [{ type: "text" as const, text: "x".repeat(2000) }], finish_reason: "stop" as const },
    ]);
    render(<App api={api} />);
    fireEvent.click((await screen.findAllByText("Long chat"))[0]!);
    await screen.findAllByTestId("message-assistant");
    const messages = screen.getByTestId("messages");
    const view = layout(messages);
    view.scrollTo(0);
    expect((screen.getByLabelText("Message") as HTMLTextAreaElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Jump to latest" }));
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
    expect(document.activeElement).toBe(messages);
  });

  it("follows a tool card that is added during the turn, unless the person has scrolled up", async () => {
    const { api, emit } = fakeApi();
    render(<App api={api} />);
    const box = await screen.findByLabelText("Message");
    fireEvent.change(box, { target: { value: "hi" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("run-progress");
    const view = layout(screen.getByTestId("messages"));
    view.scrollTo(Math.max(0, view.bottom()));
    const before = view.bottom();
    act(() => emit({ type: "tool_call_started", message_id: "id-3", call_id: "c1", name: "artifact_create", arguments: { title: "x".repeat(400) } }));
    expect(view.bottom()).toBeGreaterThan(before);
    expect(view.at()).toBeGreaterThanOrEqual(view.bottom());
    view.scrollTo(0);
    act(() => emit({ type: "tool_call_started", message_id: "id-3", call_id: "c2", name: "artifact_create", arguments: { title: "y".repeat(400) } }));
    expect(view.at()).toBe(0);
  });
});
