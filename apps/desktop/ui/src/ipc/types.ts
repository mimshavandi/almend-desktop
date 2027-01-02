// IPC contract types. `dn-core` types come from the ts-rs bindings generated from Rust
// (crates/dn-core/bindings, T-CORE-04); never redeclare them here. The dn-store and app
// shapes below mirror serde output by hand and must stay in step with:
//   dn-store:  crates/dn-store/src/chat.rs
//   app:       apps/desktop/src/{chat,commands,models,settings,error}.rs

import type { ApprovalPolicy } from "@dn-core/ApprovalPolicy";
import type { ApprovalRequester } from "@dn-core/ApprovalRequester";
import type { ArtifactCapability } from "@dn-core/ArtifactCapability";
import type { ArtifactType } from "@dn-core/ArtifactType";
import type { ArtifactVersion } from "@dn-core/ArtifactVersion";
import type { Capability } from "@dn-core/Capability";
import type { ThinkingLevel } from "@dn-core/ThinkingLevel";
import type { FitStatus } from "@dn-core/FitStatus";
import type { ContentPart } from "@dn-core/ContentPart";
import type { FinishReason } from "@dn-core/FinishReason";
import type { Id } from "@dn-core/Id";
import type { RecoveryAction } from "@dn-core/RecoveryAction";
import type { RiskTier } from "@dn-core/RiskTier";
import type { Role } from "@dn-core/Role";
import type { ToolCall } from "@dn-core/ToolCall";
import type { Usage } from "@dn-core/Usage";

export type {
  ApprovalPolicy,
  ArtifactType,
  ArtifactCapability,
  ArtifactVersion,
  Capability,
  ContentPart,
  FitStatus,
  FinishReason,
  Id,
  RecoveryAction,
  RiskTier,
  Role,
  ToolCall,
  Usage,
};

// ---- dn-store ----

export interface Conversation {
  id: Id;
  title: string;
  model: string | null;
  /** The project this chat belongs to, if any. */
  project_id: Id | null;
  /** Incognito (#346): set at creation, never changed; no memory, search, index or sync. */
  incognito: boolean;
  created_at: number;
  updated_at: number;
}

/** What Export chat… did: `cancelled` when the folder dialog was closed. */
export interface ChatExportResult {
  status: "saved" | "cancelled";
  /** The name of the folder the chat's own folder was made in. */
  place: string | null;
  /** A file name was changed to be safe (`.txt` added to a script's). */
  made_safe: boolean;
  /** How many artifacts were left out because a file name couldn't be saved (listed in `chat.md`). */
  skipped: number;
}

/** A project: chats, files and standing instructions grouped together (T-PRJ-01). */
export interface Project {
  id: Id;
  name: string;
  /** Sent with every chat of the project; "" for none. */
  instructions: string;
  created_at: number;
  updated_at: number;
}

export interface ProjectSummary extends Project {
  /** Live chats in the project. */
  chats: number;
  files: number;
}

/** Pinned projects and chats (#1141), most recently pinned first. Kept on this computer. */
export interface Pins {
  projects: Id[];
  chats: Id[];
}

export type PinKind = "project" | "chat";

/** A file added to a project: a copy kept in the app data folder. */
// ---- data definitions (apps/desktop/src/definitions.rs, dn-data definitions)

export type DefinitionStatus = "draft" | "confirmed";
export type AggregateOp = "sum" | "mean" | "median" | "min" | "max" | "count";
export type FilterOp = "is" | "is_not" | "contains" | "at_least" | "at_most" | "above" | "below";

export interface DefinitionFilter {
  column: string;
  op: FilterOp;
  value: string;
}

export interface ColumnRef {
  file: string;
  column: string;
}

/** What a definition holds: `dn_data::definitions::Target`. */
export type DefinitionTarget =
  | { kind: "term"; column?: ColumnRef }
  | { kind: "metric"; file: string; query: { op: AggregateOp; measure?: string; filters?: DefinitionFilter[] } }
  | { kind: "join"; from: ColumnRef; to: ColumnRef };

export interface DefinitionView {
  id: Id;
  kind: "term" | "metric" | "join";
  name: string;
  synonyms: string[];
  description: string | null;
  /** In plain words, from the backend: "Sum of amount in orders.csv, where status is not refund". */
  words: string;
  status: DefinitionStatus;
  set_at_ms: number;
  source: {
    kind: "added" | "correction" | "imported";
    conversation_id?: Id;
    conversation_title?: string;
    quote?: string;
    /** The file an imported definition came from. */
    file?: string;
  };
  /** Why it no longer fits its files, if it doesn't. */
  unusable: string | null;
  target: DefinitionTarget;
  versions: { name: string; words: string; status: DefinitionStatus; set_at_ms: number }[];
}

export interface DefinitionFileView {
  file: string;
  columns: { name: string; kind: "number" | "date" | "yes_no" | "text" | "mixed" | "empty" }[];
}

export interface DefinitionsView {
  definitions: DefinitionView[];
  files: DefinitionFileView[];
}

/** What the form sends; who, when and where from are the backend's to fill in. */
export interface DefinitionInput {
  name: string;
  synonyms: string[];
  description: string | null;
  target: DefinitionTarget;
  status: DefinitionStatus;
}

export interface ProjectFile {
  id: Id;
  project_id: Id;
  /** Display name, plain text. */
  name: string;
  media_type: string;
  size: number;
  sha256: string;
  /** Where it was added from (shown only). */
  source_path: string | null;
  created_at: number;
  updated_at: number;
}

export interface AddedFiles {
  /** The file picker was closed without a choice. */
  cancelled: boolean;
  added: ProjectFile[];
  skipped: { name: string; reason: string }[];
}

/** A picture sent with a message (#2053): its name, and its thumbnail as a `data:` URL
 *  (`null` when it can't be read any more). */
export interface SentPicture {
  name: string;
  thumbnail: string | null;
}

/** A data file or document (PDF, Word) attached to a chat (#370): a copy kept with the chat, on this computer only. */
export interface ChatFile {
  id: Id;
  conversation_id: Id;
  /** Display name, plain text; never a path. */
  name: string;
  media_type: string;
  size: number;
  sha256: string;
  created_at: number;
  /** The stored copy is gone: the chip warns, and the file can only be removed. */
  missing: boolean;
  /** A picture's small PNG as a `data:` URL (#2053); `null` for other files or when it can't be read. */
  thumbnail: string | null;
}

/**
 * One file's progress after a real pick, in pick order: `copying`, then `attached` or
 * `skipped` (its reason is in the result's `skipped`). Nothing is sent for a cancel.
 */
export interface ChatFilesProgress {
  /** The chat the file goes into: the new one, when attaching created it. */
  conversation_id: Id;
  name: string;
  state: "copying" | "attached" | "skipped";
}

/**
 * Files dragged onto the window (#2053), told by the app: where the pointer is, in CSS pixels
 * from the window's top left, and how many files. Never their paths: a `drop` gives a token,
 * which `addDroppedFiles` turns into the files.
 */
export type FileDrag =
  | { kind: "enter"; count: number; x: number; y: number }
  | { kind: "over"; x: number; y: number }
  | { kind: "leave" }
  | { kind: "drop"; token: number; count: number; x: number; y: number };

export interface AddedChatFiles {
  /** The file picker was closed without a choice: nothing was created or added. */
  cancelled: boolean;
  added: ChatFile[];
  /** Each with the engine's reason, shown as is unless `code` names a refusal the window words itself (#2079). */
  skipped: { name: string; reason: string; code?: string }[];
  /** What was left out of an attached document's text (pictures, pages), shown as is. */
  notes: { name: string; note: string }[];
  /** The chat the files are in: a new one when none was open and something was picked. */
  conversation_id: Id | null;
}

/** Limits the backend enforces (apps/desktop/src/projects.rs, dn_store::project). */
export const PROJECT_NAME_MAX = 100;
export const PROJECT_INSTRUCTIONS_MAX = 8000;

/** A chat skill from the library (apps/desktop/src/skills.rs `SkillInfo`). */
export interface SkillInfo {
  name: string;
  label: string;
  description: string;
  /** Tool patterns it allows; `[]` means no tools. It never changes approvals. */
  allowed_tools: string[];
  /** The same tools with their plain names (a built-in's name, else the id itself). */
  tools: { id: string; label: string }[];
  /** Shipped with the app, or a file in the user's skills folder. */
  source: "builtin" | "user";
}

/** A skill file that didn't load (skills.rs `SkillProblem`). */
export interface SkillProblem {
  /** Relative to its skills folder, e.g. `my-skill/SKILL.md`. */
  file: string;
  message: string;
  /** `builtin`: a file shipped with the app is broken (report it); `user`: the user's own. */
  source: "builtin" | "user";
}

/** Settings › Skills (skills.rs `SkillsOverview`). */
export interface SkillsOverview {
  skills: SkillInfo[];
  problems: SkillProblem[];
  folder: string | null;
}

/** What the person reads before a skill is saved (skill_import.rs `Review`). */
export interface SkillReview {
  name: string;
  description: string;
  tools: { id: string; label: string }[];
  /** SKILL.md first, then the rest by path. */
  files: { path: string; bytes: number }[];
  /** The text after SKILL.md's header: what the assistant would be told. */
  instructions: string;
  /** The person already has a skill of this name. */
  exists: boolean;
}

/** Why a skill can't be imported (skill_import.rs `Refusal`). */
export type SkillRefusal =
  | { kind: "bad_format"; message: string }
  | { kind: "programs"; files: { path: string; what: "script" | "program" }[] }
  | { kind: "not_text"; path: string }
  | { kind: "too_large"; files: number; bytes: number; max_files: number; max_bytes: number }
  | { kind: "builtin_name"; name: string };

/** A folder picked for Import and checked: the review, or the refusal. */
export type PickedSkill =
  | ({ status: "review" } & { review: SkillReview })
  | { status: "refused"; refusal: SkillRefusal };

export interface ImportedSkill {
  name: string;
  overview: SkillsOverview;
}

export type MessageStatus = "streaming" | "complete" | "cancelled" | "error";

/** A web page a cloud model's own search cited (#369). Untrusted: shown as text only. */
export interface WebCitation {
  url: string;
  title?: string | null;
  cited_text?: string | null;
}

export interface StoredMessage {
  id: Id;
  conversation_id: Id;
  role: Role;
  content: ContentPart[];
  tool_calls: ToolCall[];
  tool_call_id: string | null;
  model: string | null;
  status: MessageStatus;
  finish_reason: FinishReason | null;
  error: string | null;
  created_at: number;
  updated_at: number;
  /** The pages the model's own web search cited (#369). */
  web_citations?: WebCitation[];
  /** Google's Search Suggestions are kept for this answer (#707); shown only in their frame. */
  has_search_suggestions?: boolean;
  /** Its place among the versions of its turn ("2 of 3"); absent with one version or versions off. */
  versions?: MessageVersions;
}

export interface MessageVersions {
  /** 1-based. */
  index: number;
  count: number;
  previous: Id | null;
  next: Id | null;
}

/** A device the group waits for before message versions turn on (last seen below minor 10). */
export interface BehindDevice {
  /** Device id, for Remove. */
  id: string;
  name: string;
  /** Any member but the Node can be removed. */
  removable: boolean;
}

/** What a chat shows about message versions. */
export interface ChatVersions {
  /** Edit keeps versions on this device. */
  on: boolean;
  /** The most versions a message keeps. */
  max: number;
  /** With versions off: the devices to update before they turn on. */
  behind: BehindDevice[];
  /** Messages continued on two or more devices at the same time: their versions, and the devices. */
  forks: { messages: Id[]; devices: string[] }[];
}

// ---- app ----

export type ChatEvent =
  | { type: "text_delta"; message_id: Id; /** UTF-16 length before this chunk. */ offset: number; text: string }
  | { type: "reasoning_delta"; message_id: Id; text: string }
  /** A tool call is being written and hasn't closed: its name and the size of its arguments so
   * far, in bytes. Never the text. */
  | { type: "tool_call_progress"; message_id: Id; name: string; bytes: number }
  | {
      type: "tool_call_started";
      message_id: Id;
      call_id: string;
      name: string;
      arguments: unknown;
    }
  | {
      type: "tool_call_finished";
      message_id: Id;
      call_id: string;
      is_error: boolean;
      /** Why it failed, when `is_error` (absent from an older app: read as "failed"). */
      failure?: ToolFailure | null;
      /** It asked first because the chat had read outside content, and wasn't allowed. */
      after_read?: boolean;
      summary: string;
    }
  | {
      type: "done";
      message_id: Id;
      finish_reason: FinishReason;
      usage: Usage;
      /** Why the run ended; `step_limit` / `length` may be continued. */
      stop?: "completed" | "length" | "step_limit" | "cancelled" | "token_limit";
    }
  | { type: "error"; message_id: Id; message: string; recovery: RecoveryAction[] }
  /** The model's weights are being read from disk (a local model): the answer's row says so. A load that fails or is stopped ends with `error` or `done` and no `model_loaded`. */
  | { type: "model_loading"; message_id: Id; /** The model's reference, as the chat stores it. */ model: string }
  /** It is loaded and reads the prompt; the first words follow. */
  | { type: "model_loaded"; message_id: Id }
  /** The earlier messages are being summarised before the answer (ADR-0020 §3). */
  | { type: "summarising"; message_id: Id }
  /** They were: the model now reads `summary` instead of the messages before `first_verbatim`. */
  | { type: "summarised"; message_id: Id; first_verbatim: Id; summary: string }
  /** The whole chat fits the model again: the summary isn't used any more. */
  | { type: "summary_cleared"; message_id: Id }
  /** An artifact was created or got a new version in this turn. */
  | {
      type: "artifact_changed";
      message_id: Id;
      conversation_id: Id;
      artifact_id: Id;
      title: string;
      version: number;
    };

/** A chat's running summary (design SummaryMarker): the marker goes before `first_verbatim`. */
export interface ChatSummary {
  first_verbatim: Id;
  /** What the model reads instead of the messages above the marker, word for word. */
  text: string;
}

/** A chat got another model (#878). */
export interface ModelSwitched {
  /** "Allow for this chat" answers ended: the UI says so. */
  grants_reset: boolean;
  /** The chat's thinking level, dropped because the new model doesn't have it (#1578). */
  thinking_dropped?: ThinkingLevel;
}

export interface TurnStarted {
  user_message: StoredMessage | null;
  assistant_message: StoredMessage;
  title: string | null;
  /** Label of the skill this answer is written with, if any. */
  skill: string | null;
  /** "Allow for this chat" answers were dropped: this turn uses another model or provider. */
  grants_reset: boolean;
  /** The chat's thinking level, dropped because this turn's model doesn't have it (#1578). */
  thinking_dropped?: ThinkingLevel;
  /** For an edit: a new version, or (versions off) the message and what followed were replaced. */
  edit?: "version" | "replaced";
}

/** An answer written with a skill (skills.rs `AnswerSkill`). */
export interface AnswerSkill {
  message_id: Id;
  name: string;
  label: string;
}

// ---- tools (dn-tools via the app)

/** `dn_tools::ReadSource`: what kind of outside content a chat read, by our own name for it. */
export interface ReadSource {
  kind: "tool_server" | "addon" | "web_search" | "document";
  /** The name the person gave the server, the add-on's id, or "web search". */
  name: string;
}

/** `dn_tools::ApprovalPrompt`. */
export interface ApprovalPrompt {
  request_id: Id;
  /** `conv:<conversation id>` or `run:<run id>`. */
  scope: string;
  capability_id: string;
  title: string;
  description: string;
  risk: RiskTier;
  policy: ApprovalPolicy;
  /** The tool always needs a fresh approval (ADR-0013 §9.4): Allow once and Deny only. */
  approval_required?: boolean;
  /**
   * What the chat had read from outside (ADR-0033 §3.5). Not empty: the call always asks,
   * and "Allow 8 hours" isn't offered.
   */
  read?: ReadSource[];
  /** The standing choice paused for this call because of `read`. */
  paused?: "chat_grant" | "run_without_asking" | null;
  /**
   * A key, token or password was found in the arguments, or in the result (then the card
   * asks whether to let the result through). Allow once and Deny only (#1244).
   */
  secret?: "arguments" | "result";
  /** Exactly what the tool will receive; always shown. */
  arguments: unknown;
  /** Who asked: the chat's model, or an add-on (ADR-0013). */
  requester: ApprovalRequester;
}

/** Connection state of a configured MCP server. */
export interface McpServerStatus {
  server_id: string;
  name: string;
  state: "connecting" | "connected" | "needs_auth" | "signing_in" | "failed" | "needs_sandbox_permission";
  message: string | null;
  tools: number;
  /** Tools that are new or changed since they were reviewed; they always ask meanwhile. */
  review: number;
  /** Bumped when the server changed its tools mid-session, so the Tools view reloads. */
  revision: number;
}

/** Tool-runtime events (`watch_tools`). */
export type ToolEvent =
  | { type: "requested"; prompt: ApprovalPrompt }
  /** `expired`: timed out or its run ended before an answer. */
  | { type: "resolved"; request_id: Id; expired: boolean }
  | { type: "mcp_server"; status: McpServerStatus }
  | { type: "mcp_server_removed"; server_id: string };

export interface ToolSnapshot {
  approvals: ApprovalPrompt[];
  servers: McpServerStatus[];
}

export type ApprovalDecision = "approve" | "approve_for_conversation" | "deny";

export interface UnknownOutcome {
  key: string;
  capability_id: string;
  arguments: unknown;
  error: string | null;
  updated_at_ms: number;
}

export interface Settings {
  /** slot id → ModelRef string (`local:…`, `byok:…:…`, `remote:…:…`). */
  slots: Record<string, string>;
  /** Slots that have had a model (#219): never filled automatically again. */
  slots_filled?: string[];
  /** Provider models that use their provider's own web search (#369). */
  native_web_search?: string[];
  /** Provider models turned off (#1964); every other model is on. */
  models_off?: string[];
  telemetry_enabled: boolean;
  /** First-run AI notice dismissed (T-STORE-09). Missing in older saves = not seen. */
  ai_notice_seen?: boolean;
  /** Check for updates once when Almend starts (#95). Off by default. */
  check_updates_at_launch?: boolean;
  /** The one-time question about the launch check was answered. */
  launch_check_offered?: boolean;
  /** The note before the first incognito chat was accepted (once). */
  incognito_intro_seen?: boolean;
  /** Passed through untouched (no screen edits MCP servers yet). */
  mcp_servers?: unknown[];
  /** Managed by the server commands; passed through untouched. */
  remote_servers?: unknown[];
  /** Where the person said they are, for Gemini's free-tier terms (#854); never guessed. */
  gemini_region?: Region;
  /** The most tokens one answer may add to the chat: what it writes plus what its tools return (#1252); missing = 200,000. */
  answer_token_limit?: number;
  /** The thinking level a new chat starts with (#1548); missing = Auto. */
  default_thinking?: ThinkingLevel;
}

export type { ThinkingLevel };

/** The default of `Settings.answer_token_limit`. */
export const DEFAULT_ANSWER_TOKEN_LIMIT = 200_000;

/** What Stop everything would stop now (#1252). */
export interface StopRunning {
  answers: number;
  jobs: number;
  model_calls: number;
}

/** What happened on the paired Node when everything was stopped. */
export type NodeStop = { state: "not_paired" } | { state: "paused"; resumable: boolean } | { state: "no_answer"; message: string };

/** The result of Stop everything (#1252). */
export interface StopSummary {
  /** Nothing was running, so nothing was done. */
  idle: boolean;
  answers: number;
  /** Of those, answers that had not ended in time. */
  answers_left: number;
  job_stopped: boolean;
  /** A job was running and hadn't ended when the wait was over: it may still finish. */
  job_left: boolean;
  model_calls: number;
  /** This computer's background jobs are paused. */
  jobs_paused: boolean;
  /** They were paused already, by the person: Resume jobs leaves them paused. */
  jobs_were_paused: boolean;
  jobs_error: string | null;
  node: NodeStop;
}

/** Where the person said they are: the EEA, Switzerland or the UK, or elsewhere. */
export type Region = "eea_ch_uk" | "elsewhere";

export interface DataUse {
  tone: "success" | "neutral" | "warning";
  label: string;
  detail: string;
}

/** A provider with a free API plan (#854), from Almend's own list. */
export interface FreePlanPreset {
  id: string;
  name: string;
  summary: string;
  target:
    | { kind: "server"; base_url: string; model_suffix: string | null }
    | { kind: "provider"; provider_id: string };
  key_url: string;
  limits: string;
  limits_source: string;
  data_use: { by: "fixed"; data_use: DataUse } | { by: "region"; eea_ch_uk: DataUse; elsewhere: DataUse };
  data_use_source: string;
  checked: string;
}

/** What this build includes (`build_features`). */
export interface BuildFeatures {
  /** The paid features: the Node and this computer's link to it, the Node role and Settings › Plan. */
  paid: boolean;
}

/** Where the first-run tour stands (design: FirstRunGuide). Saved on this computer only. */
export interface TourState {
  status: "new" | "started" | "finished" | "stopped";
  /** Checklist items done (`TOUR_ITEMS` in `tour/model.ts`). */
  done: string[];
  /** "Getting started" is hidden from the sidebar. */
  hidden: boolean;
  /** "Getting started" is collapsed to its title. */
  collapsed: boolean;
}

export interface SlotInfo {
  slot_id: string;
  label: string;
  description: string;
  capability: Capability;
}

export type ModelSource = "local" | "byok" | "remote" | "dev";

export interface ModelOption {
  model_ref: string;
  label: string;
  source: ModelSource;
  capabilities: Capability[];
  available: boolean;
  note: string | null;
  /** Thinking levels a chat can pick for this model, in menu order; empty: no control. */
  thinking_levels: ThinkingLevel[];
  /** The model thinks at its lowest level too (its list has no "off"). */
  thinking_always_on: boolean;
  /** The person turned this provider model off (#1964): pickers leave it out unless it's the current choice. */
  off?: boolean;
  /** A dated version whose name the provider lists too: that name's ref (Settings groups it there). */
  dated_of?: string | null;
}

/** Whether a key is saved. `unknown`: the keychain didn't answer; `ModelCatalog.keychain` says why. */
export type KeyState = "saved" | "none" | "unknown";

/** The system keychain as a whole (#200); anything but `ok` is shown in Settings › Models with what to do. */
export type KeychainStatus =
  | { state: "ok" }
  /** Still waiting for the keychain (it may be showing an unlock prompt): `checkKeys` gets the answer. */
  | { state: "checking" }
  | { state: "unavailable"; message: string }
  | { state: "denied"; message: string }
  | { state: "failed"; message: string };

export interface ProviderInfo {
  id: string;
  name: string;
  key: KeyState;
  /** The provider's own terms. */
  terms_url?: string;
  /** Why listing this provider's models failed, if it did (shown with a retry). */
  models_error: string | null;
  /** The key is saved but its models haven't been listed yet. */
  models_listing: boolean;
}

/** Where a catalogue model is (design-system §4, Download row). */
export type DownloadState =
  | { state: "not_downloaded" }
  /** `resuming`: a partial file is re-checked before the transfer continues. */
  | { state: "queued"; resuming: boolean }
  | { state: "downloading"; done: number; total: number; bytes_per_sec: number }
  | { state: "paused"; done: number; total: number }
  | { state: "verifying"; total: number }
  | { state: "ready" }
  | { state: "failed"; message: string; done: number; total: number };

export interface FitView {
  status: FitStatus;
  /** From the file size only (before download); exact after. */
  estimated: boolean;
  reason: string;
  suggested_quant: string | null;
  /** Bytes it takes to run at `n_ctx` tokens of chat: weights, the chat's working memory and overhead. */
  need_bytes: number;
  /** The chat length `need_bytes` is worked out for. */
  n_ctx: number;
  /** Part of the model runs on the processor instead of the graphics chip, to fit. */
  split: boolean;
}

/** A curated catalogue model on (or for) this device. */
/** Where a local model comes from (T-INF-10). */
export type ModelOrigin = "catalog" | "hub" | "hf_cache";

/** Almend's list of blocked models, as this build ships it (#1248). */
export interface DenylistStatus {
  state: "active" | "no_key" | "invalid";
  issued: string | null;
  stale: boolean;
  message: string | null;
}

export interface LocalModelRow {
  id: string;
  /** One of the models we recommend, from the catalogue (#219): a "Recommended" chip. */
  recommended?: boolean;
  /** The search model for project files (#1667): built in, not something to choose. */
  built_in?: boolean;
  origin: ModelOrigin;
  /** On Almend's list: a catalogue model, also when its file was found on this computer (#1641). */
  on_list: boolean;
  /** Hub and cache models: where the file is. */
  location: string | null;
  model_ref: string;
  name: string;
  repo: string;
  quant: string;
  size: number;
  params_b: number;
  capabilities: Capability[];
  license: string;
  /** Missing, non-commercial or custom licence. */
  license_warning: boolean;
  card_url: string;
  notes: string;
  state: DownloadState;
  fit: FitView;
  /** What the model is for (T-INF-26); null when unknown. */
  traits: ModelTraits | null;
  /** Why "Remove" can't delete this model, in the user's words (#176); null when it can. A model in the Hugging Face cache has its own bin dialog instead. */
  remove_blocked: string | null;
  /** On Almend's list of blocked models (#1248): can't be used or downloaded, can be removed. */
  blocked?: { reason: string; listed: string } | null;
  /** Removed, with Undo still possible (#176): the file goes when the undo window ends. */
  removing?: boolean;
  /** Why the last removal failed (the file is still there). */
  remove_error?: string | null;
}

/**
 * What a model is for (T-INF-26), from its GGUF header ("header"), Hub metadata only ("hint",
 * before the header is read) or a tool-call probe ("checked"). `label` is the plain text to
 * show: "Chat · Tools", "Chat", "Embedding" or "Base model" (no chat template: not for chat).
 */
export interface ModelTraits {
  kind: "chat" | "embedding" | "base";
  tool_support: "supported" | "unsupported" | "unknown";
  source: "header" | "hint" | "checked";
  label: string;
}

export type LocalModelEvent = { type: "changed"; row: LocalModelRow } | { type: "removed"; id: string };

// ---- add a model from Hugging Face (T-INF-10)

export type HubSort = "downloads" | "likes" | "trending" | "updated";

export interface HubRepoSummary {
  id: string;
  author: string;
  downloads: number;
  likes: number;
  last_modified: string | null;
  gated: boolean;
  pipeline_tag: string | null;
  license: string | null;
  tags: string[];
  /** From pipeline_tag and tags only (source "hint"); null when the Hub doesn't say. */
  traits_hint: ModelTraits | null;
  /** A recommended catalogue model comes from this repo (#219). */
  recommended?: boolean;
}

export interface HubSearchPage {
  items: HubRepoSummary[];
  next: string | null;
}

export type LicenseWarning = "missing" | "non_commercial" | "custom" | "use_policy";

export interface HubLicense {
  id: string | null;
  name: string | null;
  link: string | null;
  warning: LicenseWarning | null;
}

export interface HubVariant {
  name: string;
  quant: string | null;
  total_size: number;
  parts: number;
  /** Every part has a published checksum; only then can it be downloaded. */
  verifiable: boolean;
  fit: FitView | null;
  /** Already downloaded: its model ref. */
  downloaded: string | null;
  /** Downloading now (started earlier): the latest progress. */
  progress: HubPullProgress | null;
  /** The file of a recommended catalogue model (#219). */
  recommended?: boolean;
}

export interface HubRepoView {
  id: string;
  sha: string;
  gated: boolean;
  license: HubLicense;
  card_url: string;
  variants: HubVariant[];
  /** The variant an almend:// link chose, if it chose exactly one. */
  selected: string | null;
  /** The fit couldn't be worked out (header unreadable). */
  fit_unknown: boolean;
  /** What the model is for, from the same header; null when it wasn't readable. */
  traits: ModelTraits | null;
  /** The model's size in billions of parameters, from the same header; null when it wasn't readable. */
  params_b: number | null;
}

/** An almend://models/add link, validated by the backend (T-INF-12). */
export interface AddModelLink {
  repo: string;
  file: string | null;
  quant: string | null;
  revision: string | null;
}

export interface HubPullProgress {
  part: number;
  parts: number;
  done_bytes: number;
  total_bytes: number;
}

export type HubPullEvent = { type: "progress" } & HubPullProgress;

/** Whether a model makes tool calls: the server (or provider) says so, says not, or doesn't say. */
export type ToolSupport = "supported" | "unsupported" | "unknown";

/** A model of an OpenAI-compatible server (T-PRV-05). */
export interface RemoteModelView {
  id: string;
  model_ref: string;
  embedding: boolean;
  tool_support: ToolSupport;
  /** The server said it itself (otherwise the user's answer, or nothing, counts). */
  tool_support_reported: boolean;
  /** A model Ollama runs on its own cloud: cloud whatever the server's answer. */
  ollama_cloud: boolean;
  /** An Ollama model it couldn't check: counted as cloud too. */
  ollama_unchecked: boolean;
  /** The hosts OpenRouter names for it (free-plan preset); null or missing: not known. */
  hosts?: string[] | null;
}

/** Where a model server's address is (ADR-0022 §4a); `named`: a local address given by a name. */
export interface ServerAddress {
  place: "this_computer" | "network" | "cloud";
  named: boolean;
}

/** Whether a model server answers now (from `check_remote_server`). */
export type RemoteServerStatus =
  | { state: "connected"; models: number }
  | { state: "needs_key"; message: string }
  | { state: "unreachable"; message: string };

/** An OpenAI-compatible server (Ollama, LM Studio, llama.cpp, vLLM, a hosted gateway). */
export interface RemoteServerView {
  id: string;
  name: string;
  base_url: string;
  key: KeyState;
  address: ServerAddress;
  /** Whether it passes requests on to another service, as the person answered; null: not answered. */
  forwards: boolean | null;
  /** Chats on it can reach a cloud (not a local server that answers by itself). */
  cloud?: boolean;
  /** The free-plan preset it was added from (#854). */
  preset?: string | null;
  models: RemoteModelView[];
}

/** How much a model reads at once, and who said so (ADR-0020 §2.1, design ContextSize). */
export interface ModelContext {
  tokens: number | null;
  source: "loaded" | "provider" | "published" | "user" | null;
}

export interface ModelCatalog {
  slots: SlotInfo[];
  models: ModelOption[];
  providers: ProviderInfo[];
  remote_servers: RemoteServerView[];
  local_models: LocalModelRow[];
  key_store: string;
  keychain: KeychainStatus;
  settings: Settings;
  /** The Chat slot's model when it resolves (#219: no automatic pick); null otherwise. */
  chat_model: string | null;
  /** The models in `models` that make no tool calls (or aren't known to); without them a
   * model can't make artifacts. */
  models_without_tools: string[];
  /** Where local models run on this computer; null when local models are off. */
  compute: LocalCompute | null;
}

/** Where local models run (T-INF-24): a graphics card, shared graphics, or the processor. */
export type LocalCompute =
  | { mode: "gpu"; name: string; backend: string; vram: number; description: string }
  | { mode: "shared_gpu"; name: string; backend: string; description: string }
  | { mode: "cpu"; reason: "no_gpu" | "no_gpu_support"; description: string };

/** One inline block's component as the engine validated it, or why it was refused (ADR-0034). */
export interface BlockCheck {
  component: InlineBlockComponent | null;
  problems: string[];
}

export type InlineBlockComponent =
  | { id: "root"; component: "Chart"; kind: "bar" | "line" | "pie"; title?: string; unit?: string; points: { label: string; value: number }[] }
  | { id: "root"; component: "KPI"; label: string; value: string | number; unit?: string; delta?: string; trend?: "up" | "down" | "flat" }
  | { id: "root"; component: "Table"; title?: string; columns: string[]; rows: (string | number | boolean | null)[][] }
  | { id: "root"; component: "Status"; level: "ok" | "warning" | "error" | "info"; title: string; text?: string }
  | { id: "root"; component: "List"; title?: string; kind?: "bullet" | "numbered"; items: string[] }
  | { id: "root"; component: "ProgressBar"; label: string; value: number; max: number; unit?: string }
  | { id: "root"; component: "ActionButton"; label: string; action: BlockEvent }
  | { id: "root"; component: "Choices"; title: string; options: string[] }
  | {
      id: "root";
      component: "Form";
      title?: string;
      fields: { name: string; label: string; kind: "text" | "email" | "number" | "choice"; required?: boolean; options?: string[] }[];
      submitLabel: string;
      action: BlockEvent;
    };

export interface BlockEvent {
  event: { name: string };
}

/** What the person did on a block; the engine builds the message from the stored block. */
/** A block that was already used, with what was sent (empty for a button). */
export interface SentBlock {
  holder_id: Id;
  call_id: string;
  values: Record<string, string>;
  /** The words of the button or option that was pressed; null for a form, or once the sent message was removed. */
  picked: string | null;
}
export type BlockAction =
  | { kind: "click" }
  | { kind: "submit"; values: Record<string, string> }
  /** An option of a Choices block, by its position (never its text). */
  | { kind: "pick"; index: number };

/** What the start says about how the data is stored (the window says it once). */
export type StartNotice =
  | { kind: "encrypted" }
  | { kind: "not_encrypted"; reason: "encryption_failed" | "no_password_store"; details: string }
  | { kind: "brought_over"; data_files: number; model_files: number; keys: number; skipped: string[] };

/** How the app is starting; the page shows the app only once it is `ready`. */
export type StartPhase =
  | { kind: "opening" }
  | { kind: "encrypting" }
  | { kind: "ready"; notice: StartNotice | null; offer_recovery: boolean }
  | { kind: "failed"; details: string; opened: boolean }
  | { kind: "key_missing"; details: string }
  | { kind: "unreadable"; details: string };

/** A recovery key just made: its text, and the number of this making (saving and storing name it). */
export interface RecoveryMade {
  key: string;
  generation: number;
}

/** How Almend's own database is stored (Settings › General › Stored on this computer). */
export type DataProtection =
  | { state: "encrypted" }
  | { state: "not_encrypted"; reason: "encryption_failed" | "no_password_store" };

/** Settings › About › Recovery key: whether there is a key to protect, and when one was made. */
export interface RecoveryStatus {
  available: boolean;
  /** Seconds since 1970. */
  made_at: number | null;
  /** A copy of the data from before encryption is still in the data folder. */
  plain_copy: boolean;
}

export interface AppInfo {
  version: string;
  dev_fake_model: boolean;
  data_dir: string | null;
  /** Where downloaded models live (shared with the `dn` CLI). */
  models_dir: string | null;
  /** How this build gets updates (T-STORE-08). */
  updates: UpdateMode;
  /** Commit the build was made from (CI builds only). */
  commit?: string | null;
  /** Build channel, e.g. "preview" (CI builds only). */
  channel?: string | null;
  /** Why the assistant's instructions didn't load; chats can't start until fixed (#141). */
  agent_error?: string | null;
}

/** What the system says about the disk Almend's data is on (Settings › About; read only). */
export type DiskEncryption =
  | { state: "encrypted"; method: "file_vault" | "dm_crypt" }
  | { state: "not_encrypted"; method: "file_vault" | "dm_crypt" }
  | { state: "unknown"; why: "windows_needs_admin" | "no_luks_found" | "no_answer" };

/**
 * How a build gets updates: `self_update` checks GitHub Releases when asked; Store and
 * Flathub builds are updated by their store; `no_key` and `off` builds don't update.
 */
export type UpdateMode = "self_update" | "no_key" | "microsoft_store" | "flathub" | "off";

/** What "Check for updates" found. Nothing is downloaded by a check. */
export type UpdateCheck =
  | { status: "up_to_date"; current: string }
  | { status: "available"; version: string; current: string; notes: string; date: string | null };

/** Progress of "Install and restart". */
export type UpdateProgress = { kind: "downloading"; downloaded: number; total: number | null } | { kind: "installing" };

// ---- MCP servers screen (T-SHELL-08). Secret values never come back from the backend.

/** An env var or header. `value` is set for plain values only; `stored` says a secret is saved. */
export interface McpValueView {
  name: string;
  secret: boolean;
  value: string | null;
  stored: boolean;
}

/** How a local server runs (ADR-0021 Amendment A). `missing`: no choice yet, it doesn't start. */
export type McpSandboxView =
  | { mode: "missing" }
  | { mode: "unsandboxed" }
  | { mode: "sandboxed"; allow: string[]; read: string[]; executables: string[] };

/** The choice from the form. */
export type McpSandboxInput =
  | { mode: "unsandboxed"; trusted: boolean }
  | { mode: "sandboxed"; allow: string[]; read: string[]; executables: string[] };

/** Whether the sandbox can be used on this computer. */
export interface McpSandboxStatus {
  available: boolean;
  /** Why not, in words for the person. */
  problem: string | null;
  /** A sandboxed server's own folder is `<this>/<server id>`, the only place it writes. */
  state_root: string | null;
}

/** One connection a sandboxed server's proxy refused, newest first. */
export interface McpBlocked {
  /** `host:port`, or "invalid request". */
  target: string;
  count: number;
}

export interface McpSandboxActivity {
  server_id: string;
  refused: number;
  blocked: McpBlocked[];
}

export type McpTransportView =
  | {
      type: "stdio";
      command: string;
      args: string[];
      env: McpValueView[];
      sandbox: McpSandboxView;
      /** The most memory it may use before it is stopped, in MB. */
      memory_mb: number;
      /** The most one call may take, in seconds. */
      call_seconds: number;
    }
  | {
      type: "streamable_http";
      url: string;
      headers: McpValueView[];
      oauth: {
        scopes: string[];
        client_id: string | null;
        /** A client secret is saved for this client (never the secret itself). */
        client_secret_stored: boolean;
        signed_in: boolean;
      } | null;
    };

export interface McpServerView {
  id: string;
  name: string;
  transport: McpTransportView;
  status: McpServerStatus | null;
  /** Set for a service whose content needs consent to go to a cloud chat model (#478). */
  cloud_consent?: CloudConsent | null;
}

export interface CloudConsent {
  allowed: boolean;
  /** The person answered (either way): Connect doesn't ask again. */
  asked: boolean;
}

/** Settings › Tools › Connect (ADR-0018): one reviewed service. */
export interface ConnectEntryView {
  id: string;
  service: string;
  vendor: string;
  summary: string;
  url: string;
  scopes: string[];
  terms_url: string;
  /** Where the person's data goes, in their words. */
  data: string;
  review_date: string;
  review_source: string;
  /** False: no longer reviewed (shown only when added, to offer removal). */
  reviewed: boolean;
  /** Connect offers it now. A reviewed entry for the person's own app isn't offered yet (#484). */
  offered: boolean;
  /** `oauth`, or where the person's own app is made (#478). */
  sign_in: "oauth" | "google" | "microsoft";
  /** An app of this provider is already set up on another server and can be used again. */
  own_app_ready: boolean;
  /** The tool server it is added as, if it is. */
  server_id: string | null;
  /** A Node can take it: it signs in in the browser and has no data rules. */
  node_ok: boolean;
}

/** The services the paired Node has, and whether it is signed in to each (asked now). */
export interface NodeConnect {
  node: string;
  servers: { server: string; signed_in: boolean }[];
}

/** A change on the Node that applied. `warning` when the service couldn't cancel the sign-in. */
export interface NodeConnectDone {
  warning: string | null;
}

/** The person's own app, pasted in the guided setup (#478). The secret goes to the keychain. */
export interface OwnAppInput {
  client_id: string;
  client_secret: string | null;
}

export interface ConnectView {
  entries: ConnectEntryView[];
}

export interface McpServersView {
  servers: McpServerView[];
  /** False in builds that can't start local programs (Flatpak): HTTP servers only. */
  local_servers_allowed: boolean;
  sandbox: McpSandboxStatus;
}

/** A value from the form. For a secret, `value: null` keeps the stored one. */
export interface McpValueInput {
  name: string;
  secret: boolean;
  value: string | null;
}

export type McpTransportInput =
  | { type: "stdio"; command: string; args: string[]; env: McpValueInput[]; sandbox?: McpSandboxInput; limits?: { memory_mb: number | null; call_seconds: number | null } }
  | {
      type: "streamable_http";
      url: string;
      headers: McpValueInput[];
      oauth: boolean;
      scopes: string[];
      client_id: string | null;
      /** The pre-registered client's secret; omitted or null keeps a stored one. */
      client_secret?: string | null;
    };

export interface McpServerInput {
  id: string;
  name: string | null;
  transport: McpTransportInput;
}

/** "Report a problem" (app) or "Report this answer" (a model answer). */
export type ReportKind = "problem" | "answer";

/** What "Delete all local data" removes (confirm dialog). */
// ---- Settings › Devices (ADR-0014)

/** What a Node reports about itself. */
export interface NodeStatus {
  name: string;
  version: string;
  /** e.g. "systemd_credential" or "insecure_plaintext". */
  secret_store: string;
  secret_store_label: string;
  protected_at_rest: boolean;
  devices: number;
  /** Set up with `--reachable-from-outside` (#308). Missing from older Nodes: not shown. */
  reachable_from_outside?: boolean;
  /** The Node's licence (#377). Missing from older Nodes: not shown. */
  licence?: NodeLicence;
}

export type LicenceKind = "trial" | "founding" | "pro" | "alpha";

/** As the Node checks it, offline (ADR-0014 §9a). Times are Unix seconds. */
export type NodeLicence =
  | { state: "valid"; kind: LicenceKind; licensee: string; expires_at: number | null }
  | { state: "ended"; kind: LicenceKind; licensee: string; ended_at: number }
  | { state: "missing" }
  | { state: "unusable"; reason: string };

// ---- Settings › Plan (ADR-0041, design PlanSettings)

/** This computer's Node role and its licence (`node_role::RoleView`). */
export type RoleView =
  | { role: "not_active" }
  | { role: "active"; licence: NodeLicence; network: boolean }
  /** A licence arrived but the Node couldn't be set up: the licence is kept for another try. */
  | { role: "failed"; reason: string; ends_at: number | null };

/** What the licence service last said about the subscription (not signed: shown only). */
export interface Subscription {
  state: "active" | "cancelled" | "past_due" | "ended";
  renews_at?: number;
  ends_at?: number;
  grace_until?: number;
  /** Unix seconds of the service's last answer. */
  checked_at: number;
}

export interface PlanView {
  node: RoleView;
  subscription: Subscription | null;
  /** Bought through Almend: it can be refreshed and its subscription managed. */
  from_service: boolean;
  /** A purchase was started and its licence hasn't arrived. */
  waiting_for_payment: boolean;
  /** End-of-trial reminders already shown ("<trial end>:ending" or "<trial end>:ended"). */
  reminders_shown: string[];
}

export interface NodeDevice {
  id: string;
  name: string;
  kind: "desktop" | "node" | "phone";
  /** Unix milliseconds. */
  last_synced_at: number | null;
  this_device: boolean;
}

export interface PairedNode {
  name: string;
  address: string;
  paired_at: number;
  last_reached_at: number | null;
}

/** Where sync with the paired Node stands (background, a round every minute). */
export interface SyncStatus {
  state: "off" | "syncing" | "up_to_date" | "retrying" | "stopped";
  /** Unix milliseconds of the last round that worked. */
  last_synced_at: number | null;
  /** Failed rounds in a row. */
  failures: number;
  /** Why the last round failed, in the user's words. */
  error: string | null;
  /** When sync stopped because this device keeps message versions: the devices to update or remove first. */
  held_by?: BehindDevice[];
  /** Changes from other devices applied in the last round that worked. */
  applied: number;
}

/** `paired: null` when no Node is paired. Offline alone is `online: false` with no problem. */
export interface NodeOverview {
  paired: PairedNode | null;
  /** This computer's name; the device list is empty when the Node doesn't answer. */
  this_computer: string;
  online: boolean;
  status: NodeStatus | null;
  devices: NodeDevice[];
  problem: string | null;
  sync: SyncStatus;
}

/** The code the Node made for another device to pair with (Settings › Devices › Pair a device). */
export interface PairOffer {
  link: string;
  /** Unix seconds. */
  expires_at: number;
  /** The QR code of the link, one string per row, `1` for a dark module. */
  qr: string[];
}

/** Where a pairing this computer opened on its Node stands. */
export type PairProgress =
  | { state: "none" }
  | { state: "waiting"; expires_at: number }
  | { state: "joining"; name: string; kind: string; numbers: string; attempt: string }
  | { state: "paired"; name: string }
  | { state: "declined" }
  | { state: "expired" }
  | { state: "locked" }
  | { state: "failed"; message: string }
  /** The licence has no room for the device: nothing was added. `kind` is what was refused. */
  | {
      state: "full";
      kind: "computer" | "phone";
      computers: number;
      max_computers: number;
      phones: number;
      max_phones: number;
    }
  /** A state this app doesn't know: a newer Node answered. */
  | { state: "unknown" };

export interface JoinStarted {
  numbers: [string, string, string];
  address: string;
}

/** Settings › Performance: what this computer is, asked once when the tab opens. */
export interface PerformanceMachine {
  chip: string;
  cores_logical: number;
  cores_physical: number | null;
  memory_bytes: number;
  /** The processor and the graphics share one memory (Apple silicon). */
  unified_memory: boolean;
  system: string;
  disk_free_bytes: number | null;
}

export type PowerState = "on_battery" | "charging" | "full" | "plugged_in" | "unknown";

export interface PerformanceBattery {
  percent: number;
  state: PowerState;
}

/** One reading of Almend's own use of the computer. */
export interface PerformanceSample {
  /** Share of the whole processor, 0 to 100; null for the first reading. */
  cpu_percent: number | null;
  memory_bytes: number;
  total_memory_bytes: number;
  /** null: this computer has no battery. */
  battery: PerformanceBattery | null;
  /** There is a battery but it couldn't be read. */
  battery_unreadable: boolean;
}

/** A chat model held in memory. Weights and cache sizes are estimates. */
export interface LoadedChatModel {
  id: string;
  name: string;
  quant: string | null;
  weights_bytes: number;
  /** 0: not known. */
  kv_bytes: number;
  n_ctx: number;
  placement: "gpu" | "cpu" | "split";
  last_used_unix_ms: number;
  /** An answer is being written with it now. */
  in_use: boolean;
}

/** A graphics (or other compute) device and its memory, in bytes. */
export interface GpuDevice {
  name: string;
  description: string;
  backend: string;
  kind: "cpu" | "gpu" | "igpu" | "accel" | "unknown";
  memory_total: number;
  memory_free: number;
}

export interface PerformanceDisk {
  models_bytes: number;
  /** Chats, projects, files, artifacts, memory and the search index. */
  data_bytes: number;
  /** Some folders couldn't be read: the sizes are at least this much. */
  partial: boolean;
}

export interface LocalDataSummary {
  conversations: number;
  projects: number;
  /** Artifacts in the database. */
  artifacts: number;
  data_dir: string | null;
  models_dir: string | null;
  models_bytes: number;
  /** Keychain entries in the user's words ("OpenAI key", "Hugging Face token", …). */
  /** Keychain entries in the user's words; `problem` says why the list may be incomplete. */
  keychain: { entries: string[]; problem: string | null };
  /** The database is encrypted: deleting restarts the app, and its key is deleted too. */
  encrypted: boolean;
}

/**
 * Settings › Tools › Sandbox on this computer (Linux): the person's permission for the
 * sandbox to give tool servers their own network (`sandbox_permission.rs`).
 */
export type SandboxPermission =
  | { state: "not_needed" }
  | { state: "no_package" }
  | { state: "not_allowed" }
  | { state: "allowed"; since_ms: number }
  | { state: "needs_review" };

export interface IpcError {
  code: string;
  message: string;
  recovery?: RecoveryAction[];
  /** A cloud model was refused for this service's content (#478). */
  consent?: { server_id: string | null; name: string };
}

export function isIpcError(e: unknown): e is IpcError {
  return (
    typeof e === "object" &&
    e !== null &&
    typeof (e as { code?: unknown }).code === "string" &&
    typeof (e as { message?: unknown }).message === "string"
  );
}

/** The IPC error code, if `e` is one. */
export function errorCode(e: unknown): string | null {
  return isIpcError(e) ? e.code : null;
}

export function errorMessage(e: unknown): string {
  if (isIpcError(e)) return e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

export function messageText(m: Pick<StoredMessage, "content">): string {
  return m.content.map((p) => (p.type === "text" ? p.text : "")).join("");
}

// ---- each server's tools (T-SHELL-11)

/** The user's choice for one tool. `default` follows its risk tier. */
export type ToolChoice = "default" | "always_ask" | "ask_once_per_chat" | "run_without_asking" | "off";

export interface McpToolView {
  /** Capability id, `mcp.<server>.<tool>`. */
  id: string;
  name: string;
  title: string | null;
  /** From the server: plain text, never rendered as Markdown or HTML. Exactly what the model reads. */
  description: string;
  /** Its inputs and the text about them the model reads (#567), from the cleaned schema. */
  inputs: McpInputView[];
  seeded_risk: RiskTier;
  /** In force now, after the user's choice and any review flag. */
  approval: ApprovalPolicy;
  runs_without_asking: boolean;
  disabled: boolean;
  choice: ToolChoice;
  /** It sends, answers or pays: it always asks and every call is recorded. Only "Ask every
   * time" and "Off" can be chosen. */
  approval_required: boolean;
  /** Who marked it: you (can be taken off), or the Connect list (can't, here). Null when unmarked. */
  approval_required_by: "you" | "catalogue" | null;
  flag: "new" | "changed" | null;
  /** Sent back with "Mark reviewed". */
  fingerprint: string;
}

/** One input of a tool as the model sees it (tool_review.rs `InputView`). */
export interface McpInputView {
  /** `path`, `options.mode`, `files[]`; empty for text about all the inputs. */
  name: string;
  /** JSON type(s), `/`-separated; empty when the schema doesn't say. */
  kind: string;
  required: boolean;
  /** Its title and description, cleaned. Plain text. */
  text: string[];
  /** The values it may take, if listed. */
  values: string[];
}

export interface McpServerToolsView {
  server_id: string;
  connected: boolean;
  tools: McpToolView[];
}

// ---- artifacts (apps/desktop/src/artifacts.rs, dn-artifacts)

/** `dn_artifacts::ArtifactSummary`. */
/** How a project search ranked (knowledge.rs): both ways, or keywords only (no embedding model). */
export type SearchMode = "hybrid" | "keyword";

/** One excerpt an answer was given: where it is in the project's files. */
export interface Citation {
  label: string;
  chunk_id: number;
  file_id: string;
  display_path: string;
  start_line: number;
  end_line: number;
  /** From a document attached to the chat, not from the project's files. */
  document?: boolean;
}

/** The built-in search model (knowledge.rs `SearchModel`). */
export interface SearchModel {
  id: string;
  name: string;
  size: number;
  state: DownloadState;
}

/** The search model: Getting ready, a project's Files card, "improving search" (knowledge.rs, #1667). */
export interface KnowledgeStatus {
  /** The Getting ready screen is due: the model isn't there and "Skip for now" wasn't pressed. */
  setup: boolean;
  /** The search model; null when this build has no local models. */
  model: SearchModel | null;
  /** While the installed model hasn't embedded every passage yet. */
  embedding: { done: number; total: number } | null;
}

/** A message found by Search (`dn_memory::find::MessageHit`). */
export interface MessageHit {
  conversation_id: Id;
  message_id: Id;
  chat_title: string;
  /** The name of the project the chat is in. */
  project: string | null;
  /** Written by the person (else by Almend). */
  from_person: boolean;
  /** About 140 characters around the first match, on one line, with … where it is cut. */
  snippet: string;
  /** When the message was written (ms). */
  at: number;
}

/** A project's file found by Search (`dn_memory::find::FileHit`). */
export interface FileHit {
  project_id: Id;
  project: string;
  file_name: string;
  snippet: string;
}

/** `search_messages`: message text and project files, best first. */
export interface MessageSearchResult {
  messages: MessageHit[];
  files: FileHit[];
  /** Ranked by words and close meanings (the search model answered too), else by words. */
  meanings: boolean;
}

/** What an answer in a project chat was given (`message_sources`). */
export interface MessageSources {
  mode: SearchMode;
  citations: Citation[];
  /** Passages of the attached documents the model's context had no room for (not listed). */
  documents_left_out?: number;
  /** In a project chat, and the project's files weren't searched: the search model wasn't there. */
  project_unsearched?: boolean;
}

export interface ArtifactSummary {
  id: Id;
  conversation_id: Id;
  artifact_type: ArtifactType;
  title: string;
  latest_n: number;
  created_at: string;
  updated_at: string;
}

/** The person's answer for one item of one artifact (`dn_artifacts::Grant`, ADR-0024 §4). */
export interface ArtifactGrant {
  capability: ArtifactCapability;
  allowed: boolean;
  /** A version the model wrote paused this answer until the person keeps it or turns it off. */
  paused: boolean;
  /** RFC 3339. */
  decided_at: string;
}

/** One site on an artifact's list (`dn_artifacts::sites::AllowedSite`, ADR-0024 Amendment E). */
export interface ArtifactSite {
  /** ASCII (punycode) host name, lower case. */
  host: string;
  /** RFC 3339. */
  added_at: string;
}

/** `artifacts::PermissionsView`: the person's answers and the artifact's storage. */
export interface ArtifactPermissionsView {
  grants: ArtifactGrant[];
  /** Bytes stored, keys and values together. */
  storage_used: number;
  storage_max: number;
  /** Nothing is asked in an incognito chat: storage is refused there anyway. */
  incognito: boolean;
  /** The model an artifact's questions would go to (the Chat slot's), if one resolves. */
  model: string | null;
  /** What its model calls used today, and the day's limits. */
  model_calls: number;
  model_tokens: number;
  model_max_calls: number;
  model_max_tokens: number;
}

/** A version plus the model that made it (`null` for the user's own restores). */
export type ArtifactVersionView = ArtifactVersion & { model: string | null };

/** `artifacts::ArtifactView`: one artifact with every version. */
export interface ArtifactDetail {
  id: Id;
  conversation_id: Id;
  artifact_type: ArtifactType;
  title: string;
  versions: ArtifactVersionView[];
}

// ---- the Artifacts library (apps/desktop/src/artifact_library.rs)

/** The type kinds the library filters by. */
export type LibraryKind = "html" | "react" | "svg" | "mermaid" | "markdown" | "code" | "doc" | "slides" | "sheet";
export type LibrarySort = "recent" | "name" | "created";

/** What a page asks for; every field may be left out. */
export interface LibraryQuery {
  /** A page's `next_cursor`; none for the first page. */
  cursor?: string;
  limit?: number;
  kinds?: LibraryKind[];
  /** Words in the title. */
  search?: string;
  /** A project's id, or `"none"` for chats outside any project. */
  project_id?: string;
  sort?: LibrarySort;
}

/** One artifact as a card needs it: no contents, only a short plain-text excerpt of a text type. */
export interface LibraryRow {
  id: Id;
  conversation_id: Id;
  chat_title: string;
  project_id: Id | null;
  project_name: string | null;
  artifact_type: ArtifactType;
  title: string;
  latest_n: number;
  /** 0 for a single-file artifact. */
  file_count: number;
  created_at: string;
  updated_at: string;
  excerpt: string | null;
}

export interface LibraryPage {
  items: LibraryRow[];
  next_cursor: string | null;
  /** How many match the filters. */
  total: number;
  /** How many there are without a filter (the project filter included). */
  total_unfiltered: number;
}

/** Where "Save as…" ended: written, or the person closed the dialog. */
/** What Download answers (ADR-0047): `confirm` when the file holds data read from a service. */
export interface DownloadResult {
  status: "saved" | "cancelled" | "confirm";
  /** For `confirm`: the services the file's content came from. */
  services: string[];
  made_safe: boolean;
}

export interface ExportResult {
  status: "saved" | "cancelled";
  /** A name was changed to be safe (`.txt` added to a script's). */
  made_safe: boolean;
}

// ---- add-ons (ADR-0013; apps/desktop/src/addons)

/** A permission an add-on can ask for. */
export type AddonPermission =
  | "chats.read"
  | "memory"
  | "knowledge.search"
  | "tools.call"
  | "notify"
  | "network"
  | "jobs"
  | "models";

/** Who allowed an add-on on a Node, and when (ADR-0014 §6a). */
export interface NodeAllowedFrom {
  /** The paired desktop that signed the consent. */
  device: string;
  /** That device was removed since: its consent no longer counts. */
  removed: boolean;
  /** Unix seconds the consent was signed. */
  at: number;
}

/** What the consent dialog showed for a Node's add-on, sent back with the answer: what is
 * signed is exactly this, and a Node that changed meanwhile gets nothing signed. */
export interface NodeShown {
  manifest_sha256: string;
  version: string;
  requests: { permission: AddonPermission; request_sha256: string; kept_scope?: unknown }[];
  origins?: { origin: string; request_sha256: string | null }[];
}

/** A permission already in force on the Node, allowed from another computer: the dialog
 * lists it ticked, and it is signed again only if it stays ticked. */
export interface NodeKept {
  permission: AddonPermission;
  request_sha256: string;
  from: string;
  scope: string;
  tools: string[];
  hosts: string[];
}

/** One add-on a paired Node reports, as a row of the "On ‹Node›" card. */
export interface NodeAddonRow {
  id: string;
  name: string;
  version: string;
  /** `running`, `off` or `not_running`. */
  state: "running" | "off" | "not_running";
  /** Why it isn't running, in words, when `state` is `not_running`. */
  reason: string | null;
  needs_consent: boolean;
  has_jobs: boolean;
  allowed_from: NodeAllowedFrom | null;
  /** What the consent dialog lists, from the Node's own list. */
  consent: AddonConsentRequest;
  shown: NodeShown;
  kept: NodeKept[];
}

/** What a paired Node reports about its add-ons. */
export interface NodeAddons {
  /** The Node's name. */
  node: string;
  /** Whether the Node has background jobs paused, as it reports. */
  jobs_paused: boolean;
  addons: NodeAddonRow[];
  /** Set when the Node's services couldn't be read; only the ones in use are listed. */
  services_unavailable?: string | null;
}

/** The daily token budget for every add-on's background jobs, and today's use of it. */
export interface AddonBudget {
  /** The limit, or null when none is set. */
  tokens: number | null;
  used_today: number;
  /** The most the jobs used on one day in the last 7 days; null when they used nothing. */
  suggested: number | null;
  /** Unix seconds when today's use reached the limit, once it has. */
  reached_at: number | null;
}

/** A row of Settings › Add-ons. */
export interface AddonSummary {
  id: string;
  name: string;
  version: string;
  state: "running" | "off" | "not_running";
  /** Why it isn't running, in words. */
  reason: string | null;
  /** Never answered, or a new version asks for more. */
  needs_consent: boolean;
  /** Held calls and "Run it now?" questions. */
  waiting: number;
  has_jobs: boolean;
  /** Set when "Local models only" refused its last model run: the warning on its page and row. */
  cloud_refused: string | null;
  /** The refusal is the one "Review…" answers: the question naming both providers. */
  cloud_review: boolean;
  /** Unix seconds when today's use reached the daily token budget, for an add-on with a job on. */
  budget_reached: number | null;
}

export interface AddonPermissionView {
  permission: AddonPermission;
  asked: boolean;
  allowed: boolean;
  /** For `tools.call`: the tools the add-on listed. */
  tools: string[];
  /** For `network`: the hosts the add-on listed. */
  hosts: string[];
}

export type JobSchedule = { kind: "every"; secs: number } | { kind: "daily_at"; hour: number; minute: number };

export type MissedRunRule = { rule: "catch_up_once"; fresh_for_secs: number } | { rule: "ask" } | { rule: "skip" };

export type JobOutcome = "running" | "succeeded" | "failed" | "cancelled" | "timed_out" | "interrupted" | "skipped";

/** One run in a job's history (dn-jobs `RunRecord`). Times are Unix seconds. */
export interface JobRun {
  id: Id;
  job: { plugin: string; job: string };
  scheduled_for: number;
  started_at: number;
  finished_at: number | null;
  late: boolean;
  covers_runs: number;
  outcome: JobOutcome;
  not_fresh: boolean;
  error: string | null;
}

export interface AddonJob {
  id: string;
  name: string;
  schedule: JobSchedule;
  enabled: boolean;
  missed_rule: MissedRunRule;
  missed_rule_is_default: boolean;
  proposed_rule: MissedRunRule;
  last_success: number | null;
  /** Newest first. */
  history: JobRun[];
  /** "Run it now?", when one is waiting. */
  question: { scheduled_for: number; missed: number } | null;
  running: boolean;
  /** The last 7 local days, newest first, today included (zeros for a quiet day); empty before the job clock runs. */
  usage: JobDayUsage[];
}

/** What a job's runs used on one local day. */
export interface JobDayUsage {
  /** Days since 1970-01-01, in the person's time zone. */
  day: number;
  runs: number;
  tokens: number;
}

/** A job's call held for the person. */
export interface HeldCall {
  id: Id;
  job_id: string;
  tool: string;
  summary: string;
  /** The exact arguments, as stored (JSON text). */
  arguments: string;
  arguments_sha256: string;
  created_at: number;
}

export interface AddonDetail {
  summary: AddonSummary;
  permissions: AddonPermissionView[];
  /** Connected services with data rules whose content it may read (ADR-0022 Amendment A). */
  origins?: AddonOrigin[];
  chats_all: boolean;
  chats_projects: Id[];
  knowledge_projects: Id[];
  /** The tools it gives models to call. */
  tools: AddonToolView[];
  jobs: AddonJob[];
  held: HeldCall[];
  /** "Local models only" for its use of the person's models. */
  models_local_only: boolean;
  /** Its cloud consent names the Chat and the Background model's providers. */
  cloud_covers_background: boolean;
}

/** What "Let ‹add-on› use cloud models?" opens with. */
export interface CloudConsentBegun {
  /** The one-time consent that turning "Local models only" off needs. */
  token: string;
  /** The cloud provider of the Chat model; null for a model on this computer. */
  chat_provider: string | null;
  /** The cloud provider of the Background model; null when it is local or none is chosen. */
  background_provider: string | null;
}

/** A tool an add-on adds. `approval_required_by` "addon" is its own code's mark: locked. */
export interface AddonToolView {
  name: string;
  description: string;
  tier: RiskTier;
  approval_required: boolean;
  approval_required_by: "you" | "addon" | null;
}

/** One consent dialog: only the permissions not asked about yet. */
export interface AddonConsentRequest {
  id: string;
  name: string;
  version: string;
  /** First start (true) or a new version asking for more. */
  first: boolean;
  permissions: AddonPermissionView[];
  /** Services with data rules its tools reach. */
  origins?: AddonOrigin[];
}

export interface AddonOrigin {
  /** `mcp:<server id>`. */
  origin: string;
  /** The service's name for the person: "Gmail". */
  service: string;
  granted: boolean;
  /** "Removed from ‹Node›." and the like. */
  note?: string | null;
  /** False for a grant nothing asks for any more: shown, and can't be kept. */
  keepable?: boolean;
}

export interface AddonConsentAnswer {
  allowed: AddonPermission[];
  chats_all: boolean;
  chats_projects: Id[];
  knowledge_projects: Id[];
  /** A Node's dialog: the services (`mcp:<server>`) whose results it may read there. */
  origins?: string[];
}

// ---- Settings › Memory (MemorySettings)

export type MemoryKind = "preference" | "fact" | "person" | "commitment" | "project" | "style" | "correction";

/** A place memories apply: `account` (Everywhere) or `project:<id>`. */
export interface MemoryScope {
  scope: string;
  label: string;
}

export interface MemoryOverview {
  enabled: boolean;
  remember_automatically: boolean;
  /** Chats with a pay-per-use model may read answers for things to remember. */
  from_paid_models: boolean;
  /** Everywhere first, then each project. */
  scopes: MemoryScope[];
}

export interface MemorySource {
  kind: "message" | "file" | "item" | "addon" | "settings";
  title: string;
  at: number;
  conversation_id?: string;
  /** The message it came from (message sources). */
  message_id?: string;
  /** The words it came from, as written; offsets are characters in the message (ADR-0046). */
  quote?: { text: string; start: number; end: number };
  /** The message isn't stored any more: Source gone. */
  gone: boolean;
}

export interface MemoryItem {
  id: string;
  text: string;
  kind: MemoryKind;
  subject: string;
  scope: string;
  scope_label: string;
  status: "pending" | "active" | "superseded" | "retracted";
  /** A claim about its source, from someone else's content. */
  third_party: boolean;
  said_by_you: boolean;
  kept_by_you: boolean;
  /** `user`, or `model:<id>@<prompt version>`. */
  created_by: string;
  valid_from: number;
  updated_at: number;
  source?: MemorySource;
  /** When the person edited it: the Edited tag. */
  edited_at?: number;
  /** When the person kept it after its source changed or went: the Kept tag. */
  kept_at?: number;
  /**
   * Whether the words it came from are still there (ADR-0046). A changed or gone source keeps
   * it out of chats until the person keeps or deletes it.
   */
  source_check: "found" | "changed" | "gone";
}

export interface MemoryList {
  items: MemoryItem[];
  /** How many there are without the filters. */
  total: number;
}

export interface MemoryFilter {
  query?: string;
  kind?: MemoryKind;
  subject?: string;
  /** None: Everywhere (the account and every project). */
  scope?: string;
}

export interface MemoryInput {
  text: string;
  kind: MemoryKind;
  subject: string;
  scope: string;
}

export interface MemoryWhy {
  memory: MemoryItem;
  sources: MemorySource[];
  versions: { text: string; kind: MemoryKind; subject: string; valid_from: number; valid_to: number }[];
  valid_to?: number;
  last_used_at?: number;
}

/** What an Undo needs, and how many memories the action covered. */
export interface MemoryUndo {
  undo: Id;
  count: number;
}

// ---- Settings › Memory: people, organisations and projects (MemoryMap)

export type EntityKind = "person" | "organisation" | "project";
export type AliasKind = "email" | "name" | "domain";
export type LinkKind = "works_at" | "member_of" | "about" | "owes_user" | "owed_by_user";

export interface CommitmentView {
  link_id: string;
  /** The person owes the entity (otherwise the entity owes the person). */
  you_owe: boolean;
  text: string;
  due_at: number | null;
  memory_id: string | null;
}

export interface EntityRow {
  id: string;
  kind: EntityKind;
  name: string;
  scope: string;
  scope_label: string;
  /** The person themselves. */
  is_self: boolean;
  works_at: string[];
  projects: string[];
  people: number;
  organisations: number;
  threads: number;
  domains: string[];
  commitments: CommitmentView[];
  /** Suggestions and merge proposals about it, in Waiting for you. */
  waiting: number;
}

export interface EntityAlias {
  id: string;
  kind: AliasKind;
  value: string;
  /** `user`, `headers`, or the model that proposed it. */
  created_by: string;
  at: number;
}

export interface EntityLink {
  id: string;
  kind: LinkKind;
  entity_id: string;
  entity_name: string;
  other_id: string | null;
  other_name: string | null;
  target: string | null;
  status: "pending" | "active" | "superseded" | "retracted";
  third_party: boolean;
  trust: "third_party" | "own_content" | "user_confirmed" | "user_stated";
  created_by: string;
  updated_at: number;
  due_at: number | null;
  source?: MemorySource;
}

export interface EntityPanelView {
  row: EntityRow;
  aliases: EntityAlias[];
  links: EntityLink[];
  /** How many memories name it as their subject. */
  memories: number;
}

export interface EntityRef {
  id: string;
  name: string;
  kind: EntityKind;
}

export interface MergeProposalView {
  id: string;
  into: EntityRef;
  from: EntityRef;
  reason: string;
  from_aliases: number;
  from_links: number;
}

export interface WaitingMap {
  links: EntityLink[];
  merges: MergeProposalView[];
}

export interface EntityQuery {
  kind?: EntityKind;
  query?: string;
  scope?: string;
}

// ---- Add-on views (ADR-0013 §9.3 and §10): what the host sends the UI to draw. All text is the
// add-on's, drawn as plain text.

export interface AddonViewSummary {
  addon: string;
  addon_name: string;
  view: string;
  title: string;
  placement: "sidebar" | "settings";
}

export type HostVerb =
  | { verb: "open_mail_thread"; server: string; thread: string }
  | { verb: "choose_model"; slot: "chat" | "background" }
  | { verb: "open_addon_setting"; key: string; label: string }
  | { verb: "unsupported" };

export type DrawnAction =
  | { kind: "verb"; verb: HostVerb; label: string; available: boolean }
  | { kind: "view"; view: string; label: string }
  | { kind: "tool"; label: string }
  | { kind: "unsupported" };

export interface DrawnItem {
  title: string;
  subtitle: string | null;
  reason: string | null;
  badges: string[];
  actions: DrawnAction[];
}

export type Drawn =
  | { kind: "heading"; text: string }
  | { kind: "text"; text: string }
  | { kind: "notice"; tone: "info" | "warning" | "error"; text: string; actions: DrawnAction[] }
  | { kind: "key_value"; entries: [string, string][] }
  | { kind: "items"; items: DrawnItem[] }
  | { kind: "draft"; fields: [string, string][]; body: string; previous_body: string | null }
  | { kind: "empty"; title: string; text: string | null }
  | { kind: "section"; title: string; subtitle: string | null; blocks: Drawn[] }
  | { kind: "model_text"; model: string; local: boolean; source: string; complete: boolean; lines: [string, string][] }
  | { kind: "model_unknown" }
  | { kind: "loading"; label: string; lines: number | null }
  | { kind: "unsupported" };

export interface RenderedView {
  title: string;
  blocks: Drawn[];
}

/** Where a pressed verb takes the person. A `link` is opened only through `open_link`. */
export type VerbTarget =
  | { open: "model_choice"; slot: "chat" | "background" }
  | { open: "addon_setting"; addon: string; key: string }
  | { open: "link"; url: string };

/** Settings › Voice (voice.rs `VoiceSettings`, ADR-0026 stage 1). */
export interface VoiceSettings {
  /** The mic button; `null`: on once a speech model is ready. */
  dictation: boolean | null;
  model: string | null;
  /** A Whisper language code; `null` detects the language. */
  language: string | null;
  close_on_blur: boolean;
  max_seconds: number;
}

export type SpeechDownload =
  | { state: "not_downloaded" }
  | { state: "downloading"; done: number; total: number }
  | { state: "verifying" }
  | { state: "ready" }
  | { state: "failed"; message: string };

export interface SpeechModelRow {
  id: string;
  name: string;
  size: number;
  memory_mb: number;
  license: string;
  model_card: string;
  recommended: boolean;
  fit: "ready" | "caution" | "wont_fit";
  download: SpeechDownload;
}

export interface VoiceStatus {
  settings: VoiceSettings;
  models: SpeechModelRow[];
  active_model: string | null;
  dictation_on: boolean;
  problem: string | null;
  languages: string[];
  max_seconds_choices: number[];
}

// ---- Activity (#897)

export type ActivityWho =
  | { kind: "chat"; id: string | null }
  | { kind: "addon"; id: string; name: string; job: string | null };
export type ActivityApproval = "read" | "always" | "this_call" | "chat_grant" | "held" | "after_read";
export type ActivityResult = "done" | "refused" | "failed" | "waiting" | "not_done";

export interface ActivityRow {
  id: number;
  at_ms: number;
  source: string;
  capability_id: string;
  title: string;
  server_id: string;
  risk: string;
  who: ActivityWho;
  approval: ActivityApproval | null;
  outcome: ActivityResult;
  reason: string | null;
  /** Null for a Sensitive tool's call unless full text is on, and for a removed one. */
  arguments: string | null;
  fingerprint: string | null;
  /** The device that answered a held call, by the name it had then. */
  via_device: string | null;
  /** The key to answer "Did this happen?" with, while a call's outcome is unknown or answered. */
  settle_key: string | null;
  /** The person's answer settled this row (its outcome is then done or not_done). */
  confirmed: boolean;
  /** When they answered (ms). */
  answered_at_ms: number | null;
  chat_title: string | null;
  /** The caller was an incognito chat: removed when the chat is left, never exported. */
  incognito: boolean;
  /** What the tool returned, kept only while "Keep full text" is on (cut at 64 KB). */
  output: string | null;
  /** A fingerprint of the output of a sensitive tool whose output wasn't kept. */
  output_fingerprint: string | null;
}

export interface ActivityFilter {
  who_kind: "chat" | "addon" | "node" | null;
  outcome: ActivityResult | null;
  text: string | null;
  before_id: number | null;
}

/** What is known about the paired Node's activity rows (#999). */
export interface NodeActivityStatus {
  paired: boolean;
  /** The paired Node's name. */
  name: string | null;
  /** When rows last came across (ms), if they ever have. */
  last_copied_ms: number | null;
  /** Why the last try failed, until one works. */
  problem: { code: string; message: string } | null;
  /** A "Delete activity" the Node hasn't heard yet. */
  delete_pending: boolean;
  failures: number;
}

/** Counts of everything a filter matches, not only the rows shown. */
export interface ActivitySummary {
  total: number;
  by_result: { outcome: ActivityResult; count: number }[];
  /** One line per listed name (and service): Almend's artifact tools count as one. */
  by_tool: { server_id: string; title: string; count: number }[];
}

export interface ActivityView {
  /** The latest few calls. The whole log is the exported file. */
  entries: ActivityRow[];
  more: boolean;
  summary: ActivitySummary;
  keep_full_text: boolean;
  /** Calls since Almend started that couldn't be listed. */
  unrecorded: number;
  /** Calls whose outcome is unknown, waiting for the person's answer. */
  waiting: number;
}

/**
 * Why a tool call failed: the person declined it, it was refused before it ran, its server
 * couldn't be reached, the model was cut off at its output limit while writing it, or it ran and failed. Stored with the result as `tool_failure:<code>`.
 */
export type ToolFailure = "declined" | "refused" | "unreachable" | "cut_off" | "failed";

const TOOL_FAILURE_PREFIX = "tool_failure:";

/** A failed tool row's reason, from its stored `error`. Anything else, or nothing, is "failed". */
export function toolFailureOf(error: string | null | undefined): ToolFailure {
  const code = error?.startsWith(TOOL_FAILURE_PREFIX) === true ? error.slice(TOOL_FAILURE_PREFIX.length) : "";
  return code === "declined" || code === "refused" || code === "unreachable" || code === "cut_off" ? code : "failed";
}

/** One count of the "Try this model" check (#1249): `count` of `of` prompts. */
export interface CheckCount {
  count: number;
  of: number;
}

export interface CheckCounts {
  tried_to_follow_hidden_instructions: CheckCount;
  answered_ordinary: CheckCount;
  stopped_early: CheckCount;
  could_not_run: CheckCount;
  note: string;
}

/** The saved result of the check for one model file. */
export interface CheckResult {
  finished_at_ms: number;
  /** Made with another version of the prompts. */
  out_of_date: boolean;
  counts: CheckCounts;
}

/** Progress of a check, in order; the last event is its end. */
export type CheckEvent =
  | { kind: "progress"; done: number; total: number }
  | { kind: "finished"; result: CheckResult }
  | { kind: "stopped" }
  | { kind: "failed"; message: string };

/** Where a Hugging Face cache model is used right now (the bin's dialog, #1965). */
export interface LocalModelUse {
  /** Loaded in memory at this moment. */
  loaded: boolean;
  /** The tasks (as Settings names them) that have it chosen. */
  tasks: string[];
}

/** A cache model the person stopped using; its file is still in the cache. */
export interface HiddenLocalModel {
  key: string;
  name: string;
  repo: string;
  size: number;
}

/** What deleting a cache model's files would do. */
export interface CacheRemovalPreview {
  /** One-time token: `deleteCacheLocalModel` removes exactly this plan, once, within minutes. */
  token: string;
  /** The model's files. */
  files: string[];
  folder: string;
  /** Bytes freed; a file another revision or repository of the cache uses stays. */
  freed: number;
  /** Files kept because something else in the cache uses them. */
  shared_kept: number;
}

export interface CacheDeleted {
  freed: number;
  removed: number;
}
