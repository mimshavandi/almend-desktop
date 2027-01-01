// Typed wrappers over the Rust commands in apps/desktop/src/commands.rs. The UI calls
// only these; `invoke` with a raw string is not used anywhere else.

import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  ActivityFilter,
  ChatExportResult,
  ActivityView,
  NodeActivityStatus,
  FreePlanPreset,
  Region,
  VoiceSettings,
  VoiceStatus,
  AddonViewSummary,
  HostVerb,
  RenderedView,
  VerbTarget,
  ChatSummary,
  JoinStarted,
  NodeOverview,
  PlanView,
  RoleView,
  PairOffer,
  PairProgress,
  ConnectView,
  OwnAppInput,
  KnowledgeStatus,
  MessageSearchResult,
  MessageSources,
  AppInfo,
  BlockAction,
  SentBlock,
  BlockCheck,
  DiskEncryption,
  ApprovalDecision,
  ArtifactCapability,
  ArtifactDetail,
  ArtifactGrant,
  ArtifactPermissionsView,
  ArtifactSite,
  ArtifactSummary,
  DownloadResult,
  ExportResult,
  LibraryPage,
  LibraryQuery,
  LocalModelEvent,
  CheckEvent,
  CheckResult,
  DenylistStatus,
  LocalModelRow,
  ToolEvent,
  ToolSnapshot,
  UnknownOutcome,
  ChatEvent,
  ChatVersions,
  Conversation,
  AnswerSkill,
  SkillInfo,
  SkillsOverview,
  PickedSkill,
  ImportedSkill,
  Id,
  AddedFiles,
  AddedChatFiles,
  ChatFile,
  SentPicture,
  ChatFilesProgress,
  FileDrag,
  Project,
  ProjectFile,
  PinKind,
  Pins,
  DefinitionInput,
  DefinitionStatus,
  DefinitionView,
  AliasKind,
  DefinitionsView,
  EntityKind,
  EntityPanelView,
  EntityQuery,
  EntityRow,
  WaitingMap,
  MemoryFilter,
  MemoryInput,
  MemoryItem,
  MemoryList,
  MemoryOverview,
  MemoryUndo,
  MemoryWhy,
  ProjectSummary,
  ModelCatalog,
  ThinkingLevel,
  ModelContext,
  RemoteServerStatus,
  ServerAddress,
  Settings,
  StopRunning,
  StopSummary,
  TourState,
  BuildFeatures,
  StoredMessage,
  TurnStarted,
  LocalDataSummary,
  GpuDevice,
  LoadedChatModel,
  PerformanceDisk,
  PerformanceMachine,
  PerformanceSample,
  ReportKind,
  McpServerInput,
  McpSandboxActivity,
  McpServersView,
  CloudConsent,
  SandboxPermission,
  McpServerToolsView,
  ToolChoice,
  HubPullEvent,
  HubRepoView,
  HubSearchPage,
  ModelTraits,
  HubSort,
  HubPullProgress,
  AddModelLink,
  StartPhase,
  RecoveryStatus,
  RecoveryMade,
  DataProtection,
  UpdateCheck,
  UpdateProgress,
  AddonBudget,
  AddonSummary,
  NodeAddons,
  NodeShown,
  NodeConnect,
  NodeConnectDone,
  AddonDetail,
  CloudConsentBegun,
  AddonConsentRequest,
  AddonConsentAnswer,
  AddonPermission,
  MissedRunRule,
  ModelSwitched,
  LocalModelUse,
  HiddenLocalModel,
  CacheRemovalPreview,
  CacheDeleted,
} from "./types";

interface Commands {
  node_addons: { args: Record<string, never>; ret: NodeAddons };
  node_connect_servers: { args: Record<string, never>; ret: NodeConnect };
  node_connect_add: { args: { entryId: string }; ret: NodeConnectDone };
  node_connect_remove: { args: { server: string }; ret: NodeConnectDone };
  node_connect_signin: { args: { server: string }; ret: null };
  node_connect_cancel_signin: { args: { server: string }; ret: null };
  node_addons_set_paused: { args: { paused: boolean }; ret: boolean };
  node_addon_consent: { args: { id: string; shown: NodeShown; answer: AddonConsentAnswer }; ret: null };
  addons_list: { args: Record<string, never>; ret: AddonSummary[] };
  addons_watch: { args: { onChange: Channel<null> }; ret: null };
  addon_detail: { args: { id: string }; ret: AddonDetail };
  addons_pending_consent: { args: Record<string, never>; ret: AddonConsentRequest[] };
  addon_views: { args: Record<string, never>; ret: AddonViewSummary[] };
  addon_view_render: { args: { addon: string; view: string }; ret: RenderedView };
  addon_view_press: { args: { addon: string; view: string; verb: HostVerb }; ret: VerbTarget };
  addon_views_watch: { args: { onChange: Channel<[string, string]> }; ret: null };
  addon_consent: { args: { id: string; asked: AddonPermission[]; answer: AddonConsentAnswer }; ret: null };
  addon_set_origin_grant: { args: { id: string; origin: string; allowed: boolean }; ret: null };
  addon_set_permission: { args: { id: string; permission: AddonPermission; on: boolean }; ret: null };
  addon_set_tool_always_ask: { args: { id: string; tool: string; on: boolean }; ret: null };
  addon_set_enabled: { args: { id: string; on: boolean }; ret: null };
  addon_cloud_consent_begin: { args: { id: string }; ret: CloudConsentBegun };
  addon_set_models_local_only: { args: { id: string; on: boolean; consent: string | null }; ret: null };
  addons_start_jobs: { args: Record<string, never>; ret: null };
  addons_paused: { args: Record<string, never>; ret: boolean };
  addons_set_paused: { args: { paused: boolean }; ret: null };
  addons_budget: { args: Record<string, never>; ret: AddonBudget };
  addons_set_budget: { args: { tokens: number | null }; ret: null };
  addon_set_job_enabled: { args: { id: string; job: string; on: boolean }; ret: null };
  addon_set_missed_rule: { args: { id: string; job: string; rule: MissedRunRule | null }; ret: null };
  addon_answer_question: { args: { id: string; job: string; runNow: boolean }; ret: null };
  addon_answer_held: { args: { heldId: Id; approve: boolean; argumentsSha256: string }; ret: null };
  app_info: { args: Record<string, never>; ret: AppInfo };
  block_check: { args: { arguments: unknown }; ret: BlockCheck };
  list_block_sends: { args: { conversationId: Id }; ret: SentBlock[] };
  send_block_action: {
    args: { conversationId: Id; messageId: Id; callId: string; action: BlockAction; onEvent: Channel<ChatEvent> };
    ret: TurnStarted;
  };
  disk_encryption: { args: Record<string, never>; ret: DiskEncryption };
  check_for_update: { args: Record<string, never>; ret: UpdateCheck };
  install_update: { args: { version: string; onProgress: Channel<UpdateProgress> }; ret: null };
  launch_update_check: { args: Record<string, never>; ret: UpdateCheck | null };
  delete_all_local_data: { args: Record<string, never>; ret: null };
  list_activity: { args: { filter: ActivityFilter }; ret: ActivityView };
  export_activity: { args: { filter: ActivityFilter }; ret: string | null };
  delete_activity: { args: Record<string, never>; ret: null };
  node_activity_status: { args: Record<string, never>; ret: NodeActivityStatus };
  retry_node_activity: { args: Record<string, never>; ret: NodeActivityStatus };
  set_activity_full_text: { args: { on: boolean }; ret: null };
  local_data_summary: { args: Record<string, never>; ret: LocalDataSummary };
  performance_machine: { args: Record<string, never>; ret: PerformanceMachine };
  performance_sample: { args: Record<string, never>; ret: PerformanceSample };
  performance_disk: { args: Record<string, never>; ret: PerformanceDisk };
  performance_stop: { args: Record<string, never>; ret: null };
  performance_loaded_models: { args: Record<string, never>; ret: LoadedChatModel[] };
  performance_gpus: { args: Record<string, never>; ret: GpuDevice[] };
  performance_unload: { args: { id: string }; ret: null };
  report_problem: { args: { kind: ReportKind; messageId: Id | null }; ret: null };
  open_link: { args: { url: string }; ret: boolean };
  open_trusted_link: { args: { url: string }; ret: boolean };
  list_mcp_servers: { args: Record<string, never>; ret: McpServersView };
  sandbox_permission_status: { args: Record<string, never>; ret: SandboxPermission };
  sandbox_permission_allow: { args: Record<string, never>; ret: SandboxPermission };
  sandbox_permission_remove: { args: Record<string, never>; ret: SandboxPermission };
  sandbox_permission_cancel: { args: Record<string, never>; ret: null };
  mcp_sandbox_activity: { args: Record<string, never>; ret: McpSandboxActivity[] };
  pick_mcp_folder: { args: Record<string, never>; ret: string | null };
  save_mcp_server: { args: { input: McpServerInput; editing: string | null }; ret: McpServersView };
  remove_mcp_server: { args: { serverId: string }; ret: McpServersView };
  connect_catalogue: { args: Record<string, never>; ret: ConnectView };
  connect_service: { args: { entryId: string }; ret: ConnectView };
  connect_own_app: { args: { entryId: string; app: OwnAppInput | null }; ret: ConnectView };
  restore_mcp_server: { args: { serverId: string }; ret: McpServersView };
  reconnect_mcp_server: { args: { serverId: string }; ret: null };
  sign_in_mcp_server: { args: { serverId: string }; ret: null };
  sign_out_mcp_server: { args: { serverId: string }; ret: McpServersView };
  list_mcp_tools: { args: { serverId: string }; ret: McpServerToolsView };
  set_cloud_consent: { args: { serverId: string; allowed: boolean }; ret: CloudConsent };
  set_mcp_tool_always_ask: { args: { serverId: string; tool: string; on: boolean }; ret: McpServerToolsView };
  set_mcp_tool_choice: { args: { serverId: string; tool: string; choice: ToolChoice }; ret: McpServerToolsView };
  mark_mcp_tools_reviewed: {
    args: { serverId: string; tools: { name: string; fingerprint: string }[] };
    ret: McpServerToolsView;
  };
  hub_search: { args: { text: string; sort: HubSort; cursor: string | null }; ret: HubSearchPage };
  hub_repo: { args: { repo: string }; ret: HubRepoView };
  hub_pull: { args: { repo: string; sha: string; variant: string; onEvent: Channel<HubPullEvent> }; ret: string };
  hub_cancel: { args: { repo: string; sha: string; variant: string }; ret: boolean };
  hub_pull_status: { args: { repo: string; sha: string; variants: string[] }; ret: Record<string, HubPullProgress> };
  watch_start: { args: { onEvent: Channel<StartPhase> }; ret: null };
  restart_app: { args: Record<string, never>; ret: null };
  recover_with_key: { args: { text: string }; ret: null };
  start_empty: { args: Record<string, never>; ret: null };
  data_protection: { args: Record<string, never>; ret: DataProtection };
  recovery_key_status: { args: Record<string, never>; ret: RecoveryStatus };
  recovery_key_make: { args: Record<string, never>; ret: RecoveryMade };
  recovery_key_confirm: { args: { generation: number }; ret: RecoveryStatus };
  recovery_key_discard: { args: { generation: number }; ret: null };
  recovery_key_save: { args: { generation: number }; ret: boolean };
  recovery_key_print: { args: Record<string, never>; ret: null };
  watch_add_links: { args: { onEvent: Channel<AddModelLink> }; ret: AddModelLink | null };
  add_link_done: { args: Record<string, never>; ret: null };
  hub_resolve_link: { args: { link: AddModelLink }; ret: HubRepoView };
  hf_token_status: { args: Record<string, never>; ret: boolean };
  set_hf_token: { args: { token: string }; ret: boolean };
  delete_hf_token: { args: Record<string, never>; ret: boolean };
  list_conversations: { args: Record<string, never>; ret: Conversation[] };
  create_conversation: { args: { projectId: Id | null; model: string | null; incognito: boolean }; ret: Conversation };
  list_projects: { args: Record<string, never>; ret: ProjectSummary[] };
  create_project: { args: { name: string }; ret: Project };
  update_project: { args: { projectId: Id; name: string; instructions: string }; ret: Project };
  delete_project: { args: { projectId: Id }; ret: number };
  restore_project: { args: { projectId: Id }; ret: null };
  move_conversation: { args: { conversationId: Id; projectId: Id | null }; ret: Id | null };
  list_project_files: { args: { projectId: Id }; ret: ProjectFile[] };
  list_unsearchable_files: { args: { projectId: Id }; ret: string[] };
  list_pins: { args: Record<string, never>; ret: Pins };
  set_pinned: { args: { kind: PinKind; id: Id; pinned: boolean }; ret: null };
  list_definitions: { args: { projectId: Id }; ret: DefinitionsView };
  save_definition: { args: { projectId: Id; id: Id | null; input: DefinitionInput }; ret: DefinitionView };
  set_definition_status: { args: { projectId: Id; id: Id; status: DefinitionStatus }; ret: DefinitionView };
  delete_definition: { args: { projectId: Id; id: Id }; ret: { undo: Id } };
  restore_definition: { args: { projectId: Id; undo: Id }; ret: DefinitionView };
  get_memory: { args: Record<string, never>; ret: MemoryOverview };
  set_memory_settings: { args: { enabled: boolean; rememberAutomatically: boolean; fromPaidModels: boolean }; ret: MemoryOverview };
  list_memories: { args: { filter: MemoryFilter }; ret: MemoryList };
  list_pending_memories: { args: Record<string, never>; ret: MemoryItem[] };
  memory_why: { args: { id: string }; ret: MemoryWhy };
  add_memory: { args: { input: MemoryInput }; ret: MemoryItem };
  edit_memory: { args: { id: string; input: MemoryInput }; ret: MemoryItem };
  keep_memory: { args: { id: string }; ret: MemoryItem };
  keep_memory_source: { args: { id: string }; ret: MemoryItem };
  dismiss_memory: { args: { id: string }; ret: MemoryUndo };
  dismiss_all_memories: { args: Record<string, never>; ret: MemoryUndo };
  undo_dismiss_memories: { args: { undo: Id }; ret: number };
  delete_memory: { args: { id: string }; ret: MemoryUndo };
  restore_memory: { args: { undo: Id }; ret: MemoryItem };
  delete_all_memories: { args: Record<string, never>; ret: MemoryUndo };
  restore_all_memories: { args: { undo: Id }; ret: { left_out: number } };
  /** The person's chosen file, or null when they cancelled. */
  export_memories: { args: Record<string, never>; ret: string | null };
  list_memory_entities: { args: { query: EntityQuery }; ret: EntityRow[] };
  memory_entity: { args: { id: string }; ret: EntityPanelView };
  list_waiting_map: { args: Record<string, never>; ret: WaitingMap };
  add_memory_entity: { args: { kind: EntityKind; name: string; scope: string }; ret: EntityRow };
  add_memory_alias: { args: { entityId: string; kind: AliasKind; value: string }; ret: EntityPanelView };
  remove_memory_alias: { args: { entityId: string; aliasId: string }; ret: EntityPanelView };
  remove_memory_link: { args: { id: string }; ret: null };
  keep_memory_link: { args: { id: string }; ret: null };
  dismiss_memory_link: { args: { id: string }; ret: null };
  keep_entities_separate: { args: { id: string }; ret: null };
  dismiss_memory_merge: { args: { id: string }; ret: null };
  merge_memory_entities: { args: { from: string; into: string }; ret: MemoryUndo };
  undo_memory_merge: { args: { undo: Id }; ret: { left_out: number } };
  delete_memory_entity: { args: { id: string }; ret: MemoryUndo };
  restore_memory_entity: { args: { undo: Id }; ret: { left_out: number } };
  add_project_files: { args: { projectId: Id }; ret: AddedFiles };
  remove_project_file: { args: { projectId: Id; fileId: Id }; ret: null };
  restore_project_file: { args: { projectId: Id; fileId: Id }; ret: null };
  list_chat_files: { args: { conversationId: Id }; ret: ChatFile[] };
  chat_picture: { args: { conversationId: Id; fileId: Id }; ret: SentPicture | null };
  add_chat_files: {
    args: { conversationId: Id | null; projectId: Id | null; model: string | null; onProgress: Channel<ChatFilesProgress> };
    ret: AddedChatFiles;
  };
  watch_file_drags: { args: { onEvent: Channel<FileDrag> }; ret: null };
  add_dropped_files: {
    args: { token: number; conversationId: Id | null; projectId: Id | null; model: string | null; onProgress: Channel<ChatFilesProgress> };
    ret: AddedChatFiles;
  };
  release_dropped_files: { args: { token: number }; ret: null };
  remove_chat_file: { args: { conversationId: Id; fileId: Id }; ret: null };
  restore_chat_file: { args: { conversationId: Id; fileId: Id }; ret: null };
  voice_status: { args: Record<string, never>; ret: VoiceStatus };
  voice_set_settings: { args: { settings: VoiceSettings }; ret: VoiceStatus };
  voice_download: { args: { id: string }; ret: null };
  voice_cancel: { args: Record<string, never>; ret: null };
  rename_conversation: { args: { conversationId: Id; title: string }; ret: null };
  delete_conversation: { args: { conversationId: Id }; ret: null };
  restore_conversation: { args: { conversationId: Id }; ret: null };
  export_chat: { args: { conversationId: Id }; ret: ChatExportResult };
  discard_incognito_chat: { args: { conversationId: Id }; ret: null };
  list_skills: { args: Record<string, never>; ret: SkillInfo[] };
  list_answer_skills: { args: { conversationId: Id }; ret: AnswerSkill[] };
  skills_overview: { args: Record<string, never>; ret: SkillsOverview };
  reload_skills: { args: Record<string, never>; ret: SkillsOverview };
  cancel_skill_import: { args: Record<string, never>; ret: null };
  pick_skill_folder: { args: Record<string, never>; ret: PickedSkill | null };
  pick_skill_zip: { args: Record<string, never>; ret: PickedSkill | null };
  import_picked_skill: { args: { replace: boolean }; ret: ImportedSkill };
  open_skills_folder: { args: Record<string, never>; ret: null };
  open_log_folder: { args: Record<string, never>; ret: null };
  get_chat_skill: { args: { conversationId: Id }; ret: string | null };
  set_chat_skill: { args: { conversationId: Id; skill: string | null }; ret: null };
  get_chat_thinking: { args: { conversationId: Id }; ret: ThinkingLevel | null };
  set_chat_thinking: { args: { conversationId: Id; level: ThinkingLevel | null }; ret: null };
  set_chat_model: { args: { conversationId: Id; model: string }; ret: ModelSwitched };
  list_messages: { args: { conversationId: Id }; ret: StoredMessage[] };
  get_chat_summary: { args: { conversationId: Id }; ret: ChatSummary | null };
  send_message: {
    args: { conversationId: Id; text: string; onEvent: Channel<ChatEvent> };
    ret: TurnStarted;
  };
  /** The app's repair of a page: like `send_message`, but this one turn has no tools. */
  send_repair_message: {
    args: { conversationId: Id; artifactId: Id; baseVersion: number; from: number; to: number; error: string; last: string | null; onEvent: Channel<ChatEvent> };
    ret: TurnStarted;
  };
  /** Saves a repair as a new version, only while the latest version is still `baseVersion`. */
  save_artifact_repair: {
    args: { conversationId: Id; artifactId: Id; baseVersion: number; from: number; to: number; oldText: string; newText: string; messageId: Id | null };
    ret: ArtifactDetail;
  };
  regenerate: { args: { conversationId: Id; model: string | null; onEvent: Channel<ChatEvent> }; ret: TurnStarted };
  edit_message: { args: { conversationId: Id; messageId: Id; text: string; onEvent: Channel<ChatEvent> }; ret: TurnStarted };
  choose_version: { args: { conversationId: Id; messageId: Id }; ret: null };
  chat_versions: { args: { conversationId: Id }; ret: ChatVersions };
  stop_generation: { args: { conversationId: Id }; ret: boolean };
  stop_everything: { args: Record<string, never>; ret: StopSummary };
  stop_everything_running: { args: Record<string, never>; ret: StopRunning };
  stop_everything_watch: { args: { onRequest: Channel<null> }; ret: null };
  close_window_watch: { args: { onRequest: Channel<null> }; ret: null };
  close_window: { args: Record<string, never>; ret: null };
  get_settings: { args: Record<string, never>; ret: Settings };
  update_settings: { args: { settings: Settings }; ret: Settings };
  build_features: { args: Record<string, never>; ret: BuildFeatures };
  get_tour: { args: Record<string, never>; ret: TourState };
  set_tour: { args: { tour: TourState }; ret: TourState };
  model_context: { args: { modelRef: string }; ret: ModelContext };
  set_model_context_size: { args: { modelRef: string; tokens: number | null }; ret: ModelContext };
  set_native_web_search: { args: { modelRef: string; on: boolean }; ret: null };
  set_models_on: { args: { modelRefs: string[]; on: boolean }; ret: null };
  model_uses: { args: Record<string, never>; ret: Record<string, number> };
  list_models: { args: Record<string, never>; ret: ModelCatalog };
  check_keys: { args: Record<string, never>; ret: ModelCatalog };
  node_overview: { args: Record<string, never>; ret: NodeOverview };
  node_role: { args: Record<string, never>; ret: RoleView };
  node_role_retry: { args: Record<string, never>; ret: RoleView };
  node_role_discard: { args: Record<string, never>; ret: RoleView };
  node_join_begin: { args: { link: string }; ret: JoinStarted };
  node_join_wait: { args: Record<string, never>; ret: NodeOverview };
  node_join_cancel: { args: Record<string, never>; ret: null };
  node_remove_device: { args: { id: string }; ret: NodeOverview };
  node_unpair: { args: Record<string, never>; ret: NodeOverview };
  node_forget: { args: Record<string, never>; ret: NodeOverview };
  plan_view: { args: Record<string, never>; ret: PlanView };
  plan_send_code: { args: { email: string; restore: boolean }; ret: null };
  plan_start_trial: { args: { email: string; code: string }; ret: PlanView };
  plan_buy: { args: Record<string, never>; ret: string };
  plan_check_payment: { args: Record<string, never>; ret: boolean };
  plan_cancel_payment: { args: Record<string, never>; ret: boolean };
  plan_enter_licence: { args: { licence: string }; ret: PlanView };
  plan_restore: { args: { email: string; code: string }; ret: PlanView };
  plan_refresh: { args: Record<string, never>; ret: PlanView };
  plan_open_subscription_page: { args: Record<string, never>; ret: null };
  plan_reminder_shown: { args: { key: string }; ret: null };
  node_sync_now: { args: Record<string, never>; ret: NodeOverview };
  node_pair_start: { args: Record<string, never>; ret: PairOffer };
  node_pair_progress: { args: Record<string, never>; ret: PairProgress };
  node_pair_answer: { args: { accepted: boolean; attempt: string; numbers: string }; ret: PairProgress };
  node_pair_cancel: { args: Record<string, never>; ret: null };
  set_provider_key: { args: { providerId: string; apiKey: string }; ret: ModelCatalog };
  delete_provider_key: { args: { providerId: string }; ret: ModelCatalog };
  add_remote_server: {
    args: { name: string; baseUrl: string; apiKey: string | null; forwards: boolean | null };
    ret: ModelCatalog;
  };
  free_plan_presets: { args: Record<string, never>; ret: FreePlanPreset[] };
  add_free_plan_server: { args: { presetId: string; apiKey: string }; ret: ModelCatalog };
  set_gemini_region: { args: { region: Region }; ret: ModelCatalog };
  check_provider_key: { args: { providerId: string }; ret: number };
  refresh_provider_models: { args: { providerId: string }; ret: ModelCatalog };
  server_address: { args: { baseUrl: string }; ret: ServerAddress };
  set_remote_server_forwards: { args: { serverId: string; forwards: boolean }; ret: ModelCatalog };
  update_remote_server: {
    args: { serverId: string; name: string; apiKey: string | null; removeKey: boolean };
    ret: ModelCatalog;
  };
  refresh_remote_server: { args: { serverId: string }; ret: ModelCatalog };
  remove_remote_server: { args: { serverId: string }; ret: ModelCatalog };
  restore_remote_server: { args: { serverId: string }; ret: ModelCatalog };
  check_remote_server: { args: { serverId: string }; ret: RemoteServerStatus };
  set_remote_model_tools: { args: { serverId: string; modelId: string; enabled: boolean }; ret: ModelCatalog };
  restore_provider_key: { args: { providerId: string }; ret: ModelCatalog };
  watch_tools: { args: { onEvent: Channel<ToolEvent> }; ret: ToolSnapshot };
  respond_approval: { args: { requestId: Id; decision: ApprovalDecision }; ret: null };
  list_unknown_outcomes: { args: { conversationId: Id | null }; ret: UnknownOutcome[] };
  resolve_unknown_outcome: { args: { key: string; happened: boolean }; ret: null };
  reopen_unknown_outcome: { args: { key: string }; ret: null };
  list_artifacts: { args: { conversationId: Id }; ret: ArtifactSummary[] };
  get_artifact: { args: { conversationId: Id; artifactId: Id }; ret: ArtifactDetail };
  list_all_artifacts: { args: { query: LibraryQuery | null }; ret: LibraryPage };
  rename_artifact: { args: { conversationId: Id; artifactId: Id; title: string }; ret: ArtifactSummary };
  delete_artifact: { args: { conversationId: Id; artifactId: Id }; ret: null };
  restore_artifact: { args: { conversationId: Id; artifactId: Id }; ret: null };
  download_file: {
    args: { conversationId: Id; messageId: Id; callId: string; confirmed: boolean };
    ret: DownloadResult;
  };
  export_artifact: { args: { conversationId: Id; artifactId: Id; version: number | null }; ret: ExportResult };
  rollback_artifact: {
    args: { conversationId: Id; artifactId: Id; toVersion: number };
    ret: ArtifactDetail;
  };
  // The pane's permissions (ADR-0024 §4).
  artifact_permissions: { args: { conversationId: Id; artifactId: Id }; ret: ArtifactPermissionsView };
  artifact_set_grant: {
    args: { conversationId: Id; artifactId: Id; capability: ArtifactCapability; allowed: boolean };
    ret: ArtifactGrant;
  };
  artifact_resolve_paused: {
    args: { conversationId: Id; artifactId: Id; seenVersion: number; keep: boolean };
    ret: ArtifactCapability[];
  };
  artifact_sites: { args: { conversationId: Id; artifactId: Id }; ret: ArtifactSite[] };
  artifact_add_site: {
    args: { conversationId: Id; artifactId: Id; site: string; understood: boolean };
    ret: ArtifactSite;
  };
  artifact_remove_site: { args: { conversationId: Id; artifactId: Id; host: string }; ret: boolean };
  /** Hosts the open renders asked for that weren't on the list, since they opened. */
  artifact_blocked_sites: { args: { artifactId: Id }; ret: string[] };
  artifact_clear_storage: { args: { conversationId: Id; artifactId: Id }; ret: number };
  // The artifact bridge (ADR-0024 §4): one render per frame, checked in Rust.
  artifact_render_open: { args: { artifactId: Id; version: number; contentSha256: string; inChild: boolean }; ret: { render: string; token: string } };
  artifact_render_close: { args: { render: string; token: string; inChild: boolean }; ret: null };
  artifact_bridge_call: {
    args: { render: string; token: string; method: string; params: unknown };
    ret: { Ok: unknown } | { Err: { code: string; message: string } };
  };
  denylist_status: { args: Record<string, never>; ret: DenylistStatus };
  model_check_result: { args: { modelId: string }; ret: CheckResult | null };
  model_check_start: { args: { modelId: string; onEvent: Channel<CheckEvent> }; ret: null };
  model_check_stop: { args: Record<string, never>; ret: null };
  model_check_delete: { args: { modelId: string }; ret: null };
  watch_local_models: { args: { onEvent: Channel<LocalModelEvent> }; ret: LocalModelRow[] };
  download_model: { args: { modelId: string }; ret: null };
  pause_download: { args: { modelId: string }; ret: null };
  remove_local_model: { args: { modelId: string }; ret: null };
  undo_remove_local_model: { args: { modelId: string }; ret: null };
  local_model_use: { args: { modelId: string }; ret: LocalModelUse };
  stop_using_local_model: { args: { modelId: string }; ret: string };
  list_hidden_local_models: { args: Record<string, never>; ret: HiddenLocalModel[] };
  use_local_model_again: { args: { key: string }; ret: null };
  preview_cache_removal: { args: { modelId: string }; ret: CacheRemovalPreview };
  delete_cache_local_model: { args: { modelId: string; token: string }; ret: CacheDeleted };
  cancel_download: { args: { modelId: string }; ret: null };
  check_model_tools: { args: { modelId: string }; ret: ModelTraits };
  // Windows artifact webview (artifactWebview.ts, ADR-0012).
  artifact_child_open: { args: { token: string; background: string | null; events: Channel<ChildEvent> }; ret: null };
  artifact_child_render: {
    args: { seq: number; html: string; nonce: string; net: boolean; title: string; bridge: { render: string; token: string } | null };
    ret: null;
  };
  artifact_child_bounds: { args: { bounds: ChildBounds | null }; ret: null };
  artifact_child_focus: { args: Record<string, never>; ret: null };
  artifact_child_close: { args: Record<string, never>; ret: null };
  // The macOS overlay title bar's double-click (titlebar.rs, #1046).
  titlebar_double_click: { args: Record<string, never>; ret: null };
  // Knowledge search (knowledge.rs, #116).
  message_sources: { args: { messageId: Id }; ret: MessageSources | null };
  knowledge_status: { args: Record<string, never>; ret: KnowledgeStatus };
  knowledge_download: { args: Record<string, never>; ret: null };
  knowledge_skip_setup: { args: Record<string, never>; ret: null };
  // Search over message text and project files (message_search.rs, #1718).
  search_messages: { args: { query: string }; ret: MessageSearchResult };
}

/** Where the artifact webview goes, in this webview's CSS pixels. */
export interface ChildBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** From the artifact webview, through Rust (`artifact_child.rs` ChildEvent). */
export type ChildEvent =
  | { kind: "frame"; seq: number; data: unknown }
  | { kind: "refused"; seq: number }
  | { kind: "focus-out"; dir: "prev" | "next" };

export type CommandName = keyof Commands;

function call<K extends CommandName>(cmd: K, args: Commands[K]["args"]): Promise<Commands[K]["ret"]> {
  return invoke<Commands[K]["ret"]>(cmd, args);
}

function channel<T>(onEvent: (ev: T) => void): Channel<T> {
  const ch = new Channel<T>();
  ch.onmessage = onEvent;
  return ch;
}

/** The most one paste carries, as the app caps it (`chat_files::MAX_PASTE_BYTES`). */
export const MAX_PASTE_BYTES = 100 * 1024 * 1024;

export const api = {
  artifactChildOpen: (token: string, background: string | null, events: Channel<ChildEvent>) =>
    call("artifact_child_open", { token, background, events }),
  artifactChildRender: (doc: Commands["artifact_child_render"]["args"]) => call("artifact_child_render", doc),
  artifactChildBounds: (bounds: ChildBounds | null) => call("artifact_child_bounds", { bounds }),
  artifactChildFocus: () => call("artifact_child_focus", {}),
  artifactChildClose: () => call("artifact_child_close", {}),
  /** Zooms, minimises or does nothing, as System Settings says for a title bar double-click (macOS). */
  titlebarDoubleClick: () => call("titlebar_double_click", {}),
  /** What an answer in a project chat was given from the project's files (null: not a project chat). */
  messageSources: (messageId: Id) => call("message_sources", { messageId }),
  /** The embedding-model offer and the progress of improving search (#171). */
  knowledgeStatus: () => call("knowledge_status", {}),
  /** "Download" (true) or "Not now" (false); remembered. */
  knowledgeDownload: () => call("knowledge_download", {}),
  knowledgeSkipSetup: () => call("knowledge_skip_setup", {}),
  /** Message text and project files that match what was typed in Search. */
  searchMessages: (query: string) => call("search_messages", { query }),
  appInfo: () => call("app_info", {}),
  /** The engine's verdict on one `show_block` call's argument (ADR-0034). */
  blockCheck: (args: unknown) => call("block_check", { arguments: args }),
  /** A click on a block: the engine builds the message from the stored block (ADR-0034 §5). */
  listBlockSends: (conversationId: Id) => call("list_block_sends", { conversationId }),
  sendBlockAction: (conversationId: Id, messageId: Id, callId: string, action: BlockAction, onEvent: (ev: ChatEvent) => void) =>
    call("send_block_action", { conversationId, messageId, callId, action, onEvent: channel(onEvent) }),
  /** Whether the disk the data folder is on is encrypted, as the system says (read only). */
  diskEncryption: () => call("disk_encryption", {}),
  /** Asks GitHub Releases for a newer version; downloads nothing. */
  checkForUpdate: () => call("check_for_update", {}),
  /**
   * The opt-in check at launch: null unless this build updates itself, the setting is on and
   * it hasn't run in this process yet. Failures are silent (null).
   */
  launchUpdateCheck: () => call("launch_update_check", {}),
  /** After the user confirmed `version`: downloads, verifies, installs and restarts. */
  installUpdate: (version: string, onProgress: (p: UpdateProgress) => void) =>
    call("install_update", { version, onProgress: channel(onProgress) }),
  /** Deletes chats, settings, tool history, models, keychain entries and window storage. */
  deleteAllLocalData: () => call("delete_all_local_data", {}),
  localDataSummary: () => call("local_data_summary", {}),
  /** Settings › Performance: what this computer is. */
  performanceMachine: () => call("performance_machine", {}),
  /** One reading of Almend's use of the computer; asked every two seconds while the tab is open. */
  performanceSample: () => call("performance_sample", {}),
  performanceDisk: () => call("performance_disk", {}),
  /** The tab closed: stop measuring the disk. */
  performanceStop: () => call("performance_stop", {}),
  performanceLoadedModels: () => call("performance_loaded_models", {}),
  performanceGpus: () => call("performance_gpus", {}),
  /** Takes a chat model out of memory; the next message to it loads it again. */
  performanceUnload: (id: string) => call("performance_unload", { id }),
  listActivity: (filter: ActivityFilter) => call("list_activity", { filter }),
  /** Asks where to save, then writes every matching call there (JSON Lines). `null`: cancelled. */
  exportActivity: (filter: ActivityFilter) => call("export_activity", { filter }),
  /** "Delete activity": every row, and the fingerprint key. */
  deleteActivity: () => call("delete_activity", {}),
  /** What is known about the paired Node's activity rows (no screen uses it yet). */
  nodeActivityStatus: () => call("node_activity_status", {}),
  /** A try now; the status after it. */
  retryNodeActivity: () => call("retry_node_activity", {}),
  setActivityFullText: (on: boolean) => call("set_activity_full_text", { on }),
  listMcpServers: () => call("list_mcp_servers", {}),
  /** Linux: whether the sandbox may give tool servers their own network (ADR-0021 B). */
  sandboxPermissionStatus: () => call("sandbox_permission_status", {}),
  /** Asks the system for the password, then adds the rule. */
  sandboxPermissionAllow: () => call("sandbox_permission_allow", {}),
  /** Asks the system for the password, then removes the rule. */
  sandboxPermissionRemove: () => call("sandbox_permission_remove", {}),
  /** Not now while the system waits for the password. */
  sandboxPermissionCancel: () => call("sandbox_permission_cancel", {}),
  /** What each connected sandboxed server tried to reach and was refused. */
  mcpSandboxActivity: () => call("mcp_sandbox_activity", {}),
  /** The system folder picker; `null` when the person closes it. */
  pickMcpFolder: () => call("pick_mcp_folder", {}),
  /** Adds (`editing: null`) or updates a server, then connects it. */
  saveMcpServer: (input: McpServerInput, editing: string | null) => call("save_mcp_server", { input, editing }),
  /** Deletes the server with its secrets and sign-in. Can't be undone. */
  removeMcpServer: (serverId: string) => call("remove_mcp_server", { serverId }),
  restoreMcpServer: (serverId: string) => call("restore_mcp_server", { serverId }),
  reconnectMcpServer: (serverId: string) => call("reconnect_mcp_server", { serverId }),
  /** Connect (ADR-0018): the reviewed services, if the catalogue's signature checks out. */
  connectCatalogue: () => call("connect_catalogue", {}),
  /** Adds a reviewed service as an ordinary tool server; sign in with `signInMcpServer`. */
  connectService: (entryId: string) => call("connect_service", { entryId }),
  /** Adds a service that signs in with the person's own app (`null`: the one already set up). */
  connectOwnApp: (entryId: string, app: OwnAppInput | null) => call("connect_own_app", { entryId, app }),
  /** Opens the server's sign-in page in the browser and waits (up to 5 minutes). */
  signInMcpServer: (serverId: string) => call("sign_in_mcp_server", { serverId }),
  /** Deletes the server's stored sign-in tokens. */
  signOutMcpServer: (serverId: string) => call("sign_out_mcp_server", { serverId }),
  /** A server's tools with their risk tier, approval and review flag. */
  listMcpTools: (serverId: string) => call("list_mcp_tools", { serverId }),
  /** Allows (or stops allowing) a service's content going to cloud chat models. */
  setCloudConsent: (serverId: string, allowed: boolean) => call("set_cloud_consent", { serverId, allowed }),
  /** Saves the user's choice for one tool and applies it now. */
  setMcpToolChoice: (serverId: string, tool: string, choice: ToolChoice) =>
    call("set_mcp_tool_choice", { serverId, tool, choice }),
  /** Marks a tool "always ask first", or takes the person's own mark off. */
  setMcpToolAlwaysAsk: (serverId: string, tool: string, on: boolean) =>
    call("set_mcp_tool_always_ask", { serverId, tool, on }),
  /** Marks new or changed tools reviewed (only the versions the user was shown). */
  markMcpToolsReviewed: (serverId: string, tools: { name: string; fingerprint: string }[]) =>
    call("mark_mcp_tools_reviewed", { serverId, tools }),
  hubSearch: (text: string, sort: HubSort, cursor: string | null = null) => call("hub_search", { text, sort, cursor }),
  hubRepo: (repo: string) => call("hub_repo", { repo }),
  /** Downloads one quantisation (verified, resumable); resolves to its model ref. */
  hubPull: (repo: string, sha: string, variant: string, onEvent: (ev: HubPullEvent) => void) =>
    call("hub_pull", { repo, sha, variant, onEvent: channel(onEvent) }),
  /** Pauses a running download; downloading again resumes it. */
  hubCancel: (repo: string, sha: string, variant: string) => call("hub_cancel", { repo, sha, variant }),
  /** Progress of running downloads of these variants (for a screen that came back). */
  hubPullStatus: (repo: string, sha: string, variants: string[]) => call("hub_pull_status", { repo, sha, variants }),
  /** almend://models/add links from the OS; resolves to one that arrived before subscribing. */
  watchStart: (onEvent: (p: StartPhase) => void) => call("watch_start", { onEvent: channel(onEvent) }),
  restartApp: () => call("restart_app", {}),
  recoverWithKey: (text: string) => call("recover_with_key", { text }),
  startEmpty: () => call("start_empty", {}),
  dataProtection: () => call("data_protection", {}),
  recoveryKeyStatus: () => call("recovery_key_status", {}),
  recoveryKeyMake: () => call("recovery_key_make", {}),
  recoveryKeyConfirm: (generation: number) => call("recovery_key_confirm", { generation }),
  recoveryKeyDiscard: (generation: number) => call("recovery_key_discard", { generation }),
  recoveryKeySave: (generation: number) => call("recovery_key_save", { generation }),
  recoveryKeyPrint: () => call("recovery_key_print", {}),
  watchAddLinks: (onEvent: (l: AddModelLink) => void) => call("watch_add_links", { onEvent: channel(onEvent) }),
  /** The link's confirmation closed: the next link may open it. */
  addLinkDone: () => call("add_link_done", {}),
  /** What a link asks for, for the confirmation screen. Downloads nothing. */
  hubResolveLink: (link: AddModelLink) => call("hub_resolve_link", { link }),
  hfTokenStatus: () => call("hf_token_status", {}),
  setHfToken: (token: string) => call("set_hf_token", { token }),
  deleteHfToken: () => call("delete_hf_token", {}),
  /**
   * Opens the prefilled issue form in the browser. For an answer, pass its message id: the
   * backend reads the model from the database. No chat content is sent.
   */
  reportProblem: (kind: ReportKind, messageId: Id | null = null) => call("report_problem", { kind, messageId }),
  /** Asks to open a link from an answer or other outside content; the backend confirms with the site first. */
  openLink: (url: string) => call("open_link", { url }),
  /**
   * Opens an address from one of the app's own buttons: at once when the backend trusts its host
   * (almend.ai), otherwise after the same confirmation.
   */
  openTrustedLink: (url: string) => call("open_trusted_link", { url }),
  listConversations: () => call("list_conversations", {}),
  /** A new chat, in `projectId` when given. */
  createConversation: (projectId: Id | null = null, model: string | null = null, incognito = false) =>
    call("create_conversation", { projectId, model, incognito }),
  listProjects: () => call("list_projects", {}),
  createProject: (name: string) => call("create_project", { name }),
  updateProject: (projectId: Id, name: string, instructions: string) =>
    call("update_project", { projectId, name, instructions }),
  /** Soft delete with its chats and files; returns how many chats went with it. */
  deleteProject: (projectId: Id) => call("delete_project", { projectId }),
  restoreProject: (projectId: Id) => call("restore_project", { projectId }),
  /** Moves a chat into a project, or out with `null`; returns the project it was in, for Undo. */
  moveConversation: (conversationId: Id, projectId: Id | null) =>
    call("move_conversation", { conversationId, projectId }),
  listProjectFiles: (projectId: Id) => call("list_project_files", { projectId }),
  /** Names of a project's files left out of search because they hold a key, token or password. */
  listUnsearchableFiles: (projectId: Id) => call("list_unsearchable_files", { projectId }),
  listPins: () => call("list_pins", {}),
  /** Pins or unpins a project or a chat; a pin stays on this computer. */
  setPinned: (kind: PinKind, id: Id, pinned: boolean) => call("set_pinned", { kind, id, pinned }),
  /** The project's definitions, and its data files' columns for the form. */
  listDefinitions: (projectId: Id) => call("list_definitions", { projectId }),
  /** Adds (`id` null) or edits a definition the person wrote. */
  saveDefinition: (projectId: Id, id: Id | null, input: DefinitionInput) =>
    call("save_definition", { projectId, id, input }),
  setDefinitionStatus: (projectId: Id, id: Id, status: DefinitionStatus) =>
    call("set_definition_status", { projectId, id, status }),
  /** Deletes a definition; the returned token puts it back (Undo) for a short time. */
  deleteDefinition: (projectId: Id, id: Id) => call("delete_definition", { projectId, id }),
  restoreDefinition: (projectId: Id, undo: Id) => call("restore_definition", { projectId, undo }),
  /** Settings › Memory: the switches and the places memories apply. */
  getMemory: () => call("get_memory", {}),
  setMemorySettings: (enabled: boolean, rememberAutomatically: boolean, fromPaidModels: boolean) =>
    call("set_memory_settings", { enabled, rememberAutomatically, fromPaidModels }),
  listMemories: (filter: MemoryFilter) => call("list_memories", { filter }),
  listPendingMemories: () => call("list_pending_memories", {}),
  memoryWhy: (id: string) => call("memory_why", { id }),
  addMemory: (input: MemoryInput) => call("add_memory", { input }),
  editMemory: (id: string, input: MemoryInput) => call("edit_memory", { id, input }),
  keepMemory: (id: string) => call("keep_memory", { id }),
  keepMemorySource: (id: string) => call("keep_memory_source", { id }),
  dismissMemory: (id: string) => call("dismiss_memory", { id }),
  dismissAllMemories: () => call("dismiss_all_memories", {}),
  undoDismissMemories: (undo: Id) => call("undo_dismiss_memories", { undo }),
  deleteMemory: (id: string) => call("delete_memory", { id }),
  restoreMemory: (undo: Id) => call("restore_memory", { undo }),
  /** Deletes the account's and projects' memories and the people, organisations and projects in them. */
  deleteAllMemories: () => call("delete_all_memories", {}),
  restoreAllMemories: (undo: Id) => call("restore_all_memories", { undo }),
  /** Asks where to save, then writes the export there. */
  exportMemories: () => call("export_memories", {}),
  listMemoryEntities: (query: EntityQuery) => call("list_memory_entities", { query }),
  memoryEntity: (id: string) => call("memory_entity", { id }),
  listWaitingMap: () => call("list_waiting_map", {}),
  addMemoryEntity: (kind: EntityKind, name: string, scope: string) => call("add_memory_entity", { kind, name, scope }),
  addMemoryAlias: (entityId: string, kind: AliasKind, value: string) => call("add_memory_alias", { entityId, kind, value }),
  removeMemoryAlias: (entityId: string, aliasId: string) => call("remove_memory_alias", { entityId, aliasId }),
  removeMemoryLink: (id: string) => call("remove_memory_link", { id }),
  keepMemoryLink: (id: string) => call("keep_memory_link", { id }),
  dismissMemoryLink: (id: string) => call("dismiss_memory_link", { id }),
  keepEntitiesSeparate: (id: string) => call("keep_entities_separate", { id }),
  dismissMemoryMerge: (id: string) => call("dismiss_memory_merge", { id }),
  mergeMemoryEntities: (from: string, into: string) => call("merge_memory_entities", { from, into }),
  undoMemoryMerge: (undo: Id) => call("undo_memory_merge", { undo }),
  deleteMemoryEntity: (id: string) => call("delete_memory_entity", { id }),
  restoreMemoryEntity: (undo: Id) => call("restore_memory_entity", { undo }),
  /** Opens the system file picker (shown by the backend) and copies the picked files in. */
  addProjectFiles: (projectId: Id) => call("add_project_files", { projectId }),
  removeProjectFile: (projectId: Id, fileId: Id) => call("remove_project_file", { projectId, fileId }),
  restoreProjectFile: (projectId: Id, fileId: Id) => call("restore_project_file", { projectId, fileId }),
  /** The data files attached to a chat (#370). */
  listChatFiles: (conversationId: Id) => call("list_chat_files", { conversationId }),
  /**
   * Opens the system file picker (from Rust) and copies the picked data files into the chat.
   * With no chat open, the chat is created (in `projectId`, if given) only once something is
   * picked, so cancelling leaves nothing behind. `onProgress` follows each picked file:
   * copying, then attached or skipped.
   */
  addChatFiles: (
    conversationId: Id | null,
    projectId: Id | null,
    model: string | null,
    onProgress: (p: ChatFilesProgress) => void,
  ) => call("add_chat_files", { conversationId, projectId, model, onProgress: channel(onProgress) }),
  /** Files dragged onto the window (#2053): positions and counts, never paths. */
  watchFileDrags: (onEvent: (d: FileDrag) => void) => call("watch_file_drags", { onEvent: channel(onEvent) }),
  /** Attaches the files of a drop that landed on the chat, as `addChatFiles` does with picked ones. */
  addDroppedFiles: (
    token: number,
    conversationId: Id | null,
    projectId: Id | null,
    model: string | null,
    onProgress: (p: ChatFilesProgress) => void,
  ) => call("add_dropped_files", { token, conversationId, projectId, model, onProgress: channel(onProgress) }),
  /** Lets a drop go without attaching it: it landed off the chat, or the chat can't take files. */
  releaseDroppedFiles: (token: number) => call("release_dropped_files", { token }),
  /**
   * Attaches files pasted into the message box (⌘V, #2053), as `addChatFiles` does with picked
   * ones. The page has their bytes, never a path: they go as the body, one after another, with
   * their names and sizes in a header.
   */
  addPastedFiles: async (
    files: File[],
    conversationId: Id | null,
    projectId: Id | null,
    model: string | null,
  ): Promise<AddedChatFiles> => {
    // Checked before any file is read into memory; the app checks the bytes again.
    if (files.reduce((n, f) => n + f.size, 0) > MAX_PASTE_BYTES) {
      throw new Error("Those files are too large to paste. Attach them with + › Attach files… instead.");
    }
    const parts = await Promise.all(files.map(async (f) => new Uint8Array(await f.arrayBuffer())));
    const body = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
      body.set(p, at);
      at += p.length;
    }
    const about = JSON.stringify({
      files: files.map((f, i) => ({ name: f.name, size: parts[i]?.length ?? 0 })),
      conversation_id: conversationId,
      project_id: projectId,
      model,
    });
    // Base64 of the UTF-8 JSON: a header carries only ASCII, and names needn't be.
    const header = btoa(Array.from(new TextEncoder().encode(about), (b) => String.fromCharCode(b)).join(""));
    return invoke<AddedChatFiles>("add_pasted_files", body, { headers: { "x-almend-paste": header } });
  },
  /** The thumbnail of a picture sent with a message in this chat, as a `data:` URL. */
  chatPicture: (conversationId: Id, fileId: Id) => call("chat_picture", { conversationId, fileId }),
  /** Removes a chat file for now; `restoreChatFile` brings it back during the Undo. */
  removeChatFile: (conversationId: Id, fileId: Id) => call("remove_chat_file", { conversationId, fileId }),
  restoreChatFile: (conversationId: Id, fileId: Id) => call("restore_chat_file", { conversationId, fileId }),
  /** Dictation (ADR-0026 stage 1): speech models and Settings › Voice. */
  voiceStatus: () => call("voice_status", {}),
  voiceSetSettings: (settings: VoiceSettings) => call("voice_set_settings", { settings }),
  /** Downloads a speech model (and the voice detector); only from the person's click. */
  voiceDownload: (id: string) => call("voice_download", { id }),
  voiceCancel: () => call("voice_cancel", {}),
  /** One clip, 16 kHz mono samples, sent as the raw body (no JSON). Returns the text heard. */
  voiceTranscribe: (pcm: Float32Array): Promise<{ text: string }> =>
    invoke<{ text: string }>("voice_transcribe", new Uint8Array(pcm.buffer, pcm.byteOffset, pcm.byteLength)),
  renameConversation: (conversationId: Id, title: string) =>
    call("rename_conversation", { conversationId, title }),
  deleteConversation: (conversationId: Id) => call("delete_conversation", { conversationId }),
  restoreConversation: (conversationId: Id) => call("restore_conversation", { conversationId }),
  exportChat: (conversationId: Id) => call("export_chat", { conversationId }),
  /** Deletes an incognito chat for good, with what it kept: no Undo. Any other chat is refused. */
  discardIncognitoChat: (conversationId: Id) => call("discard_incognito_chat", { conversationId }),
  listMessages: (conversationId: Id) => call("list_messages", { conversationId }),
  /** The chat's running summary, if its earlier messages were summarised for the model. */
  getChatSummary: (conversationId: Id) => call("get_chat_summary", { conversationId }),
  listSkills: () => call("list_skills", {}),
  /** Which answers of a chat were written with a skill, with its label then. */
  listAnswerSkills: (conversationId: Id) => call("list_answer_skills", { conversationId }),
  skillsOverview: () => call("skills_overview", {}),
  /** Reads the skills folders again. */
  reloadSkills: () => call("reload_skills", {}),
  /** The system folder picker for Import; the app keeps the pick. `null` when closed; refused with the reason when it isn't a skill folder. */
  pickSkillFolder: () => call("pick_skill_folder", {}),
  pickSkillZip: () => call("pick_skill_zip", {}),
  /** Forgets the pick when the person cancels the replace question. */
  cancelSkillImport: () => call("cancel_skill_import", {}),
  /** Copies the picked folder into the skills folder and reloads. Without `replace`, a skill of the same name is refused with code "exists". */
  importPickedSkill: (replace: boolean) => call("import_picked_skill", { replace }),
  /** Opens the user's skills folder (created if missing) in the file manager. */
  openSkillsFolder: () => call("open_skills_folder", {}),
  openLogFolder: () => call("open_log_folder", {}),
  getChatSkill: (conversationId: Id) => call("get_chat_skill", { conversationId }),
  /** Applies from the chat's next answer on; `null` = no skill. */
  setChatSkill: (conversationId: Id, skill: string | null) =>
    call("set_chat_skill", { conversationId, skill }),
  /** The thinking level chosen for this chat; `null` = none chosen (the default for new chats, or Auto). */
  getChatThinking: (conversationId: Id) => call("get_chat_thinking", { conversationId }),
  /** Applies from the chat's next answer on; `null` = none chosen. */
  setChatThinking: (conversationId: Id, level: ThinkingLevel | null) =>
    call("set_chat_thinking", { conversationId, level }),
  /** Gives this chat another model (#878); the Chat slot stays the default for new chats. */
  setChatModel: (conversationId: Id, model: string) =>
    call("set_chat_model", { conversationId, model }),
  sendMessage: (conversationId: Id, text: string, onEvent: (ev: ChatEvent) => void) =>
    call("send_message", { conversationId, text, onEvent: channel(onEvent) }),
  sendRepairMessage: (conversationId: Id, artifactId: Id, baseVersion: number, from: number, to: number, error: string, last: string | null, onEvent: (ev: ChatEvent) => void) =>
    call("send_repair_message", { conversationId, artifactId, baseVersion, from, to, error, last, onEvent: channel(onEvent) }),
  saveArtifactRepair: (conversationId: Id, artifactId: Id, baseVersion: number, from: number, to: number, oldText: string, newText: string, messageId: Id | null) =>
    call("save_artifact_repair", { conversationId, artifactId, baseVersion, from, to, oldText, newText, messageId }),
  // `model`: answer with it for this answer only; the chat keeps its own.
  regenerate: (conversationId: Id, onEvent: (ev: ChatEvent) => void, model?: string) =>
    call("regenerate", { conversationId, model: model ?? null, onEvent: channel(onEvent) }),
  /** Edits a sent message and answers it again: a new version with versions on, a replacement with them off. */
  editMessage: (conversationId: Id, messageId: Id, text: string, onEvent: (ev: ChatEvent) => void) =>
    call("edit_message", { conversationId, messageId, text, onEvent: channel(onEvent) }),
  /** Shows another version of a message, with its answers (kept on this device). */
  chooseVersion: (conversationId: Id, messageId: Id) => call("choose_version", { conversationId, messageId }),
  chatVersions: (conversationId: Id) => call("chat_versions", { conversationId }),
  stopGeneration: (conversationId: Id) => call("stop_generation", { conversationId }),
  /** Stops every answer and background job and pauses the jobs (#1252). */
  stopEverything: () => call("stop_everything", {}),
  stopEverythingRunning: () => call("stop_everything_running", {}),
  /** The Mac menu's Stop everything: `onRequest` runs when it is chosen. */
  stopEverythingWatch: (onRequest: () => void) =>
    call("stop_everything_watch", { onRequest: channel<null>(() => onRequest()) }),
  /** The Mac menu's Close Window (⌘W): `onRequest` runs when it is chosen, and the page answers. */
  closeWindowWatch: (onRequest: () => void) =>
    call("close_window_watch", { onRequest: channel<null>(() => onRequest()) }),
  /** Closes this window: what ⌘W does when no artifact tab has the focus. */
  closeWindow: () => call("close_window", {}),
  getSettings: () => call("get_settings", {}),
  updateSettings: (settings: Settings) => call("update_settings", { settings }),
  buildFeatures: () => call("build_features", {}),
  getTour: () => call("get_tour", {}),
  setTour: (tour: TourState) => call("set_tour", { tour }),
  modelContext: (modelRef: string) => call("model_context", { modelRef }),
  setModelContextSize: (modelRef: string, tokens: number | null) =>
    call("set_model_context_size", { modelRef, tokens }),
  setNativeWebSearch: (modelRef: string, on: boolean) => call("set_native_web_search", { modelRef, on }),
  setModelsOn: (modelRefs: string[], on: boolean) => call("set_models_on", { modelRefs, on }),
  modelUses: () => call("model_uses", {}),
  listModels: () => call("list_models", {}),
  /** The catalog once the keychain has answered, however long that takes (an unlock prompt). */
  checkKeys: () => call("check_keys", {}),
  /** The paired Node's status and devices, asked now. */
  nodeOverview: () => call("node_overview", {}),
  /** Whether this computer is the Node, and its licence (a build without the Node answers "not active"). */
  nodeRole: () => call("node_role", {}),
  /** Tries again to make this computer the Node with the licence a failed activation kept. */
  nodeRoleRetry: () => call("node_role_retry", {}),
  nodeRoleDiscard: () => call("node_role_discard", {}),
  /** Settings › Plan: the plan's state on this computer. */
  planView: () => call("plan_view", {}),
  /** Sends a 6-digit code to the email, for a trial or a restore. */
  planSendCode: (email: string, restore: boolean) => call("plan_send_code", { email, restore }),
  planStartTrial: (email: string, code: string) => call("plan_start_trial", { email, code }),
  /** Starts a purchase; returns the checkout page to open in the browser. */
  planBuy: () => call("plan_buy", {}),
  /** Whether the waiting purchase's licence arrived (and was stored). */
  planCheckPayment: () => call("plan_check_payment", {}),
  planCancelPayment: () => call("plan_cancel_payment", {}),
  planEnterLicence: (licence: string) => call("plan_enter_licence", { licence }),
  planRestore: (email: string, code: string) => call("plan_restore", { email, code }),
  planRefresh: () => call("plan_refresh", {}),
  /** Opens the subscription page in the browser; the backend gets its address and never returns it. */
  planOpenSubscriptionPage: () => call("plan_open_subscription_page", {}),
  planReminderShown: (key: string) => call("plan_reminder_shown", { key }),
  /** Starts joining the Node in a `dn node pair` link; returns the check numbers. */
  nodeJoinBegin: (link: string) => call("node_join_begin", { link }),
  /** Resolves once the person answered on the Node (no time limit). */
  nodeJoinWait: () => call("node_join_wait", {}),
  nodeJoinCancel: () => call("node_join_cancel", {}),
  nodeRemoveDevice: (id: string) => call("node_remove_device", { id }),
  nodeUnpair: () => call("node_unpair", {}),
  /** Forgets the Node on this computer only (the Node keeps listing it). */
  nodeForget: () => call("node_forget", {}),
  /** A sync round at once; after sync stopped, it starts again. */
  nodeSyncNow: () => call("node_sync_now", {}),
  /** Asks the Node for a code that pairs another device (it holds it for 10 minutes). */
  nodePairStart: () => call("node_pair_start", {}),
  /** Where that pairing stands: waiting, the check numbers, or how it ended. */
  nodePairProgress: () => call("node_pair_progress", {}),
  /** "They match" (true) or "They don't match" (false), for the attempt and numbers on screen. */
  nodePairAnswer: (accepted: boolean, attempt: string, numbers: string) =>
    call("node_pair_answer", { accepted, attempt, numbers }),
  /** Closing the dialog: the code stops working. */
  nodePairCancel: () => call("node_pair_cancel", {}),
  setProviderKey: (providerId: string, apiKey: string) =>
    call("set_provider_key", { providerId, apiKey }),
  deleteProviderKey: (providerId: string) => call("delete_provider_key", { providerId }),
  restoreProviderKey: (providerId: string) => call("restore_provider_key", { providerId }),
  addRemoteServer: (name: string, baseUrl: string, apiKey: string | null, forwards: boolean | null) =>
    call("add_remote_server", { name, baseUrl, apiKey, forwards }),
  freePlanPresets: () => call("free_plan_presets", {}),
  addFreePlanServer: (presetId: string, apiKey: string) => call("add_free_plan_server", { presetId, apiKey }),
  setGeminiRegion: (region: Region) => call("set_gemini_region", { region }),
  checkProviderKey: (providerId: string) => call("check_provider_key", { providerId }),
  refreshProviderModels: (providerId: string) => call("refresh_provider_models", { providerId }),
  serverAddress: (baseUrl: string) => call("server_address", { baseUrl }),
  setRemoteServerForwards: (serverId: string, forwards: boolean) =>
    call("set_remote_server_forwards", { serverId, forwards }),
  updateRemoteServer: (serverId: string, name: string, apiKey: string | null, removeKey: boolean) =>
    call("update_remote_server", { serverId, name, apiKey, removeKey }),
  refreshRemoteServer: (serverId: string) => call("refresh_remote_server", { serverId }),
  removeRemoteServer: (serverId: string) => call("remove_remote_server", { serverId }),
  restoreRemoteServer: (serverId: string) => call("restore_remote_server", { serverId }),
  checkRemoteServer: (serverId: string) => call("check_remote_server", { serverId }),
  setRemoteModelTools: (serverId: string, modelId: string, enabled: boolean) =>
    call("set_remote_model_tools", { serverId, modelId, enabled }),
  watchTools: (onEvent: (ev: ToolEvent) => void) =>
    call("watch_tools", { onEvent: channel(onEvent) }),
  respondApproval: (requestId: Id, decision: ApprovalDecision) =>
    call("respond_approval", { requestId, decision }),
  listUnknownOutcomes: (conversationId: Id | null) =>
    call("list_unknown_outcomes", { conversationId }),
  resolveUnknownOutcome: (key: string, happened: boolean) =>
    call("resolve_unknown_outcome", { key, happened }),
  reopenUnknownOutcome: (key: string) => call("reopen_unknown_outcome", { key }),
  listArtifacts: (conversationId: Id) => call("list_artifacts", { conversationId }),
  getArtifact: (conversationId: Id, artifactId: Id) =>
    call("get_artifact", { conversationId, artifactId }),
  /** The Artifacts page: every artifact of every chat, one filtered and sorted page at a time. */
  listAllArtifacts: (query: LibraryQuery | null = null) => call("list_all_artifacts", { query }),
  renameArtifact: (conversationId: Id, artifactId: Id, title: string) =>
    call("rename_artifact", { conversationId, artifactId, title }),
  /** Hidden at once, gone for good at the next start; `restoreArtifact` is its Undo. */
  deleteArtifact: (conversationId: Id, artifactId: Id) => call("delete_artifact", { conversationId, artifactId }),
  restoreArtifact: (conversationId: Id, artifactId: Id) => call("restore_artifact", { conversationId, artifactId }),
  /** Builds the file of a stored `file_create` call and asks where to save it (ADR-0047). */
  downloadFile: (conversationId: Id, messageId: Id, callId: string, confirmed: boolean) =>
    call("download_file", { conversationId, messageId, callId, confirmed }),
  /** Asks where to save, then writes the artifact there (`version`: the latest when none). */
  exportArtifact: (conversationId: Id, artifactId: Id, version: number | null = null) =>
    call("export_artifact", { conversationId, artifactId, version }),
  rollbackArtifact: (conversationId: Id, artifactId: Id, toVersion: number) =>
    call("rollback_artifact", { conversationId, artifactId, toVersion }),
  artifactPermissions: (conversationId: Id, artifactId: Id) =>
    call("artifact_permissions", { conversationId, artifactId }),
  artifactSetGrant: (conversationId: Id, artifactId: Id, capability: ArtifactCapability, allowed: boolean) =>
    call("artifact_set_grant", { conversationId, artifactId, capability, allowed }),
  /** "Keep its permissions?": restore (`keep`) or turn off what a model's version paused. */
  artifactResolvePaused: (conversationId: Id, artifactId: Id, seenVersion: number, keep: boolean) =>
    call("artifact_resolve_paused", { conversationId, artifactId, seenVersion, keep }),
  artifactSites: (conversationId: Id, artifactId: Id) => call("artifact_sites", { conversationId, artifactId }),
  /** `understood`: the person saw what the site will receive (the pane's second step). */
  artifactAddSite: (conversationId: Id, artifactId: Id, site: string, understood: boolean) =>
    call("artifact_add_site", { conversationId, artifactId, site, understood }),
  artifactRemoveSite: (conversationId: Id, artifactId: Id, host: string) =>
    call("artifact_remove_site", { conversationId, artifactId, host }),
  artifactBlockedSites: (artifactId: Id) => call("artifact_blocked_sites", { artifactId }),
  artifactClearStorage: (conversationId: Id, artifactId: Id) =>
    call("artifact_clear_storage", { conversationId, artifactId }),
  /** `contentSha256`: lower-case hex SHA-256 of the version's `content` the host will run. */
  artifactRenderOpen: (artifactId: Id, version: number, contentSha256: string, inChild: boolean) =>
    call("artifact_render_open", { artifactId, version, contentSha256, inChild }),
  artifactRenderClose: (render: string, token: string, inChild: boolean) =>
    call("artifact_render_close", { render, token, inChild }),
  artifactBridgeCall: (render: string, token: string, method: string, params: unknown) =>
    call("artifact_bridge_call", { render, token, method, params }),
  denylistStatus: () => call("denylist_status", {}),
  /** The saved "Try this model" result for the model's current file (#1249). */
  modelCheckResult: (modelId: string) => call("model_check_result", { modelId }),
  /** Runs the check on this device; only when the person chose it. Ends with a finished, stopped or failed event. */
  modelCheckStart: (modelId: string, onEvent: (ev: CheckEvent) => void) =>
    call("model_check_start", { modelId, onEvent: channel(onEvent) }),
  modelCheckStop: () => call("model_check_stop", {}),
  modelCheckDelete: (modelId: string) => call("model_check_delete", { modelId }),
  watchLocalModels: (onEvent: (ev: LocalModelEvent) => void) =>
    call("watch_local_models", { onEvent: channel(onEvent) }),
  downloadModel: (modelId: string) => call("download_model", { modelId }),
  pauseDownload: (modelId: string) => call("pause_download", { modelId }),
  /**
   * Removes a downloaded model with Undo (#176): it stops being offered at once, the tasks it
   * was the model for are emptied, and its files are deleted when the undo window ends.
   * Refused with a user message when `remove_blocked` is set.
   */
  removeLocalModel: (modelId: string) => call("remove_local_model", { modelId }),
  /** Undo for `removeLocalModel` within its window: the model and its tasks come back. */
  undoRemoveLocalModel: (modelId: string) => call("undo_remove_local_model", { modelId }),
  /** Where a cache model is used right now: loaded in memory, and the tasks that have it chosen. */
  localModelUse: (modelId: string) => call("local_model_use", { modelId }),
  /**
   * "Stop using in Almend" for a Hugging Face cache model: it leaves every list and the tasks
   * that used it (they ask for a choice), and stays hidden after a restart. The file is not
   * touched. Returns the key `useLocalModelAgain` takes. Refused while a reply uses it.
   */
  stopUsingLocalModel: (modelId: string) => call("stop_using_local_model", { modelId }),
  /** Cache models that were stopped and are still in the cache. */
  listHiddenLocalModels: () => call("list_hidden_local_models", {}),
  /** Undo for `stopUsingLocalModel`: the model is listed again. */
  useLocalModelAgain: (key: string) => call("use_local_model_again", { key }),
  /** What deleting a cache model's files would do: its folder and the space freed. */
  previewCacheRemoval: (modelId: string) => call("preview_cache_removal", { modelId }),
  /**
   * "Delete the file too": deletes a cache model's own files, only on this explicit call and
   * only the plan `previewCacheRemoval` returned (its `token`, used once).
   * Refused with nothing deleted when anything about the files is unexpected.
   */
  deleteCacheLocalModel: (modelId: string, token: string) => call("delete_cache_local_model", { modelId, token }),
  /** Cancels a catalogue download and deletes its partial file (#176). */
  cancelDownload: (modelId: string) => call("cancel_download", { modelId }),
  /**
   * The one-time tool-call check for a local chat model with tool_support "unknown": one tiny
   * local request; the result comes back (source "checked") and the row updates.
   */
  checkModelTools: (modelId: string) => call("check_model_tools", { modelId }),
  /** The add-ons built into this copy (empty in the regular build: no Add-ons page). */
  /** What the paired Node reports. `node_addons_unavailable` when this version can't ask yet. */
  nodeAddons: () => call("node_addons", {}),
  /** The paired Node's Connect services. `node_not_paired` when there is none; `node_unreachable` when it is offline. */
  nodeConnectServers: () => call("node_connect_servers", {}),
  /** Signs a reviewed service in to the Node's list, here with this computer's key. */
  nodeConnectAdd: (entryId: string) => call("node_connect_add", { entryId }),
  /** Removes it from the Node: its sign-in is ended there and its tokens deleted, always. */
  nodeConnectRemove: (server: string) => call("node_connect_remove", { server }),
  /** Signs the Node in to a service, through this computer's browser. */
  nodeConnectSignin: (server: string) => call("node_connect_signin", { server }),
  nodeConnectCancelSignin: (server: string) => call("node_connect_cancel_signin", { server }),
  /** Resolves with the state the Node now holds. */
  nodeAddonsSetPaused: (paused: boolean) => call("node_addons_set_paused", { paused }),
  /** Signs the person's choice here and sends it to the Node. `node_unreachable` or `node_refused` when it didn't apply. */
  nodeAddonConsent: (id: string, shown: NodeShown, answer: AddonConsentAnswer) =>
    call("node_addon_consent", { id, shown, answer }),
  addonsList: () => call("addons_list", {}),
  /** Calls `onChange` when a job ran or a call was held or answered. */
  addonsWatch: (onChange: () => void) => call("addons_watch", { onChange: channel<null>(() => onChange()) }),
  addonDetail: (id: string) => call("addon_detail", { id }),
  /** Add-ons whose consent dialog should open (first start, or a new version asks for more). */
  addonsPendingConsent: () => call("addons_pending_consent", {}),
  /** The consent dialog's answer, for the permissions it showed (`asked`). */
  addonViews: () => call("addon_views", {}),
  addonViewRender: (addon: string, view: string) => call("addon_view_render", { addon, view }),
  addonViewPress: (addon: string, view: string, verb: HostVerb) => call("addon_view_press", { addon, view, verb }),
  /** Tells when an add-on asked for one of its views to be drawn again. */
  addonViewsWatch: (onChange: (addon: string, view: string) => void) =>
    call("addon_views_watch", { onChange: channel<[string, string]>(([a, v]) => onChange(a, v)) }),
  addonConsent: (id: string, asked: AddonPermission[], answer: AddonConsentAnswer) =>
    call("addon_consent", { id, asked, answer }),
  /** Turns one permission off at once, or back on (only one already asked about). */
  /** Lets an add-on read a connected service's content, or takes it away (and what it kept). */
  addonSetOriginGrant: (id: string, origin: string, allowed: boolean) =>
    call("addon_set_origin_grant", { id, origin, allowed }),
  addonSetPermission: (id: string, permission: AddonPermission, on: boolean) =>
    call("addon_set_permission", { id, permission, on }),
  /** Marks an add-on's tool "always ask first", or takes the person's own mark off. */
  addonSetToolAlwaysAsk: (id: string, tool: string, on: boolean) =>
    call("addon_set_tool_always_ask", { id, tool, on }),
  addonSetEnabled: (id: string, on: boolean) => call("addon_set_enabled", { id, on }),
  /** A one-time consent for turning "Local models only" off, issued when its confirm opens. */
  addonCloudConsentBegin: (id: string) => call("addon_cloud_consent_begin", { id }),
  /** On needs nothing; off needs the consent from `addonCloudConsentBegin`. */
  addonSetModelsLocalOnly: (id: string, on: boolean, consent: string | null = null) =>
    call("addon_set_models_local_only", { id, on, consent }),
  /** The window's offset from UTC, in minutes; background jobs start once it is known. */
  addonsStartJobs: () => call("addons_start_jobs", {}),
  addonsPaused: () => call("addons_paused", {}),
  addonsSetPaused: (paused: boolean) => call("addons_set_paused", { paused }),
  addonsBudget: () => call("addons_budget", {}),
  /** A whole number of tokens a day, or null to remove the limit. */
  addonsSetBudget: (tokens: number | null) => call("addons_set_budget", { tokens }),
  addonSetJobEnabled: (id: string, job: string, on: boolean) => call("addon_set_job_enabled", { id, job, on }),
  /** The person's missed-run rule; null goes back to the add-on's proposal. */
  addonSetMissedRule: (id: string, job: string, rule: MissedRunRule | null) =>
    call("addon_set_missed_rule", { id, job, rule }),
  /** "Run it now?": Run now (true) or Skip. */
  addonAnswerQuestion: (id: string, job: string, runNow: boolean) =>
    call("addon_answer_question", { id, job, runNow }),
  /** "Allow once" (approve) or "Dismiss" a held call, for the arguments shown. */
  addonAnswerHeld: (heldId: Id, approve: boolean, argumentsSha256: string) =>
    call("addon_answer_held", { heldId, approve, argumentsSha256 }),
};

export type Api = typeof api;
