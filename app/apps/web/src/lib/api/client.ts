import type {
  AfAttachRetryRequest,
  AfAttachRetryResponse,
  AfOperationResult,
  ApproveRecallMemoryRequest,
  ApproveRecallMemoryResponse,
  ArchivedSessionsPage,
  ArchivedSessionsQueryInit,
  ArchiveSessionResponse,
  AutonomyLevel,
  CancelLimitResumeRequest,
  ChangeLimitResumeRequest,
  ClaudeSdkStatus,
  CloneProjectRequest,
  CloneProjectResponse,
  CompactSessionResponse,
  ConflictRecord,
  ContextHandoffRequest,
  ContextHandoffResponse,
  CreateEmptyProjectRequest,
  CreateEmptyProjectResponse,
  CreateProjectRequest,
  CreateProjectResponse,
  DeleteSessionResponse,
  DiffResult,
  DiffScope,
  DisconnectGithubResponse,
  ExecutionBackendsResponse,
  ExecutionDecision,
  FeatureStatusResponse,
  ForkConfirmRequest,
  ForkPreviewRequest,
  ForkPreviewResponse,
  ForkSessionRequest,
  ForkSessionResponse,
  FsListResponse,
  GitCommitRequest,
  GitCommitResponse,
  GitPushRequest,
  GitPushResponse,
  GitStatusResponse,
  HandoffSessionRequest,
  HandoffSessionResponse,
  HealthResponse,
  HideProviderHistoryResponse,
  HostResumeResponse,
  HostStatusResponse,
  InboxItem,
  LimitResumeMutationResponse,
  LoginCommandResponse,
  LoginToolId,
  MaterialRef,
  OwnerItemSource,
  OwnerTranscriptSearchResponse,
  PolicySurface,
  Project,
  ProjectCheck,
  ProjectMaterialPreviewResponse,
  ProjectMaterialsListResponse,
  ProjectReviewOutcomes,
  PromoteSessionRequestInit,
  PromoteSessionResponse,
  ProviderCliUpdateStatus,
  ProviderCliUpdateTriggerResponse,
  ProviderHistoryResponse,
  RecallMemoryListResponse,
  RefreshModelsResponse,
  RefreshProjectResponse,
  RemoveSessionWorktreeRequest,
  RemoveSessionWorktreeResponse,
  ResolveConflictRequestInit,
  ResolveConflictResponse,
  RestoreFilesRequest,
  RestoreFilesResponse,
  ReviewSessionRequest,
  ReviewSessionResponse,
  RevokeRecallMemoryResponse,
  RuntimeResponse,
  Session,
  SessionDetail,
  SessionFileContent,
  SessionFileList,
  SessionSnapshot,
  SessionSnapshotQuery,
  SessionTranscriptExport,
  Settings,
  SettingsPatch,
  SetupStatus,
  SlashCommand,
  Snapshot,
  SpeechSummaryResponse,
  StarterIssueRevalidationResponse,
  StarterIssuesListResponse,
  StartSessionRequestInit,
  StartSessionResponse,
  StartSideChatRequest,
  StartSideChatResponse,
  StopSubagentRequest,
  StopSubagentResponse,
  ToolOutputResponse,
  TranscriptSearchResponse,
  TranscriptSearchRole,
  UiServerMessage,
  UpdateProjectRequest,
  UpdateSessionRequest,
  UpdateStatus,
  UserInputInit,
  WorktreeRemovalTarget,
} from "@codeden/contracts";
import type { BotAnswerChange, ProviderBinding } from "@codeden/contracts/bots";
import type { CommentPolicyReport } from "@/components/ui/decision-card";
import type { DraftScope } from "@/stores/connection";
import type { AutomationsApi } from "./automations-api";
import type { BotBackupsApi } from "./bot-backups-api";
import type { CompletionChecksApi } from "./completion-checks-api";
import type { DecisionMetricsApi } from "./decision-metrics-api";
import type { DiagnosticsApi } from "./diagnostics-api";
import type { FactoryApi } from "./factory-api";
import type {
  AgentConfigApi,
  BrowserApi,
  GithubApi,
  ImagesApi,
  McpMarketplaceApi,
  OrchestrationApi,
  SecretsApi,
  VoiceApi,
} from "./feature-apis";
import type { IncidentsApi } from "./incidents-api";
import type { MobileAccessApi } from "./mobile-access-api";
import type { AuthApi, NetworkApi } from "./network-api";
import type { PrFeedbackFixApi } from "./pr-feedback-fix-api";
import type { ProviderAccountsApi } from "./provider-accounts-api";
import type { QaApi } from "./qa-api";
import type { QueueApi } from "./queue-api";
import type { RemoteWorkApi } from "./remote-work-api";
import type { RestartResumeApi } from "./restart-resume-api";
import type { RiskBriefing } from "./risk-briefing-api";
import type { SecretRequestsApi } from "./secret-requests-api";
import type { SelfImprovementApi } from "./self-improvement-api";
import type { StudiosApi } from "./studios-api";
import type { TurnTimingApi } from "./turn-timing-api";
import type {
  AfCompositionsApi,
  MentionCandidate,
  OpenTerminalOptions,
  SaveAfCompositionBody,
  TerminalChannel,
} from "./types";
import type { UpdatesApi } from "./updates-api";
import type { WorktreeConflictsApi } from "./worktree-conflicts-api";

export type { AfCompositionsApi, SaveAfCompositionBody };

export interface InstallOriginRecoveryCounts {
  readonly sessions: number;
  readonly pendingLimitResumes: number;
  readonly pendingLimitNotifications: number;
  readonly pendingRestartContinues: number;
  readonly pendingBotRestartContinues: number;
  readonly enabledAutomations: number;
}

export interface InstallOriginRecoveryInspection {
  readonly origin: string;
  readonly markerState: string;
  readonly rollbackState: string;
  readonly settingsReadable: boolean;
  readonly allowlistKeyAbsent: boolean;
  readonly currentLimitResumeMode: string | null;
  readonly effectiveLimitResumeMode: string | null;
  readonly settingsGeneration: number;
  readonly counts: InstallOriginRecoveryCounts;
  readonly canConfirm: boolean;
  readonly blockedCode: string | null;
  readonly blockedReason: string | null;
}

export interface InstallOriginRecoveryReport {
  readonly ok: boolean;
  readonly previousMarkerState: string;
  readonly origin: string;
  readonly previousLimitResumeMode: string | null;
  readonly savedLimitResumeMode: string;
  readonly seededAllowlist: boolean;
  readonly closedResumes: number;
  readonly closedNotifications: number;
  readonly closedRestartContinues: number;
  readonly closedBotRestartContinues: number;
  readonly settingsGeneration: number;
  readonly counts: InstallOriginRecoveryCounts;
}

export type ArchiveWorktreeCleanupOutcome =
  | ArchiveSessionResponse["worktree"]
  | {
      readonly status: "unknown";
      readonly reason?: null;
      readonly message: string | null;
      readonly unpushed?: null;
    };

export type ArchiveSessionResult = Omit<ArchiveSessionResponse, "worktree"> & {
  readonly worktree: ArchiveWorktreeCleanupOutcome;
};

export type SessionDiffResult = DiffResult & {
  readonly commentPolicy?: CommentPolicyReport;
  readonly commentPolicyError?: string;
  readonly riskBriefing?: RiskBriefing;
};

/** How a message is delivered while a turn is running. */
export type SendMode = "send" | "queue" | "steer";

/** A transcript search (`GET /api/search/transcripts`): one page, newest matches first. */
export interface TranscriptSearchRequest {
  q: string;
  projectId?: string;
  /** Only sessions with this role. */
  role?: TranscriptSearchRole;
  /** False leaves out archived sessions (they are included by default). */
  includeArchived?: boolean;
  /** The previous page's `nextCursor`. */
  cursor?: string;
  /** Most hits (1–100, default 20). */
  limit?: number;
}

/** Resolve an inbox item; approvals and questions carry the agent `response`. */
export interface InboxResolution {
  status?: "resolved" | "dismissed";
  response?: RuntimeResponse;
  note?: string;
}

export type BotRouteStepSlot = "bot_turn" | "bot_draft" | "bot_polish" | "bot_media";

export interface BotRouteStepRecord {
  readonly botId: string;
  readonly routineKey: string;
  readonly seq: number;
  readonly stepKey: string;
  readonly slot: BotRouteStepSlot;
  readonly bindingId: string;
  readonly requiredCaps: readonly string[];
  readonly paramsJson: string;
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface UpsertProviderBindingBody {
  readonly harness: ProviderBinding["harness"];
  readonly model: string;
  readonly authMode: ProviderBinding["authMode"];
  readonly accountId?: string | null;
  readonly vaultRef?: string | null;
  readonly endpoint?: string | null;
  readonly adapter?: string | null;
}

export interface SwitchBotBindingBody {
  readonly bindingId: string;
  readonly expectedBindingGeneration: number;
  readonly clearBotModel: boolean;
}

export interface SetBotRouteStepInput {
  readonly seq: number;
  readonly stepKey: string;
  readonly slot: BotRouteStepSlot;
  readonly bindingId: string;
  readonly requiredCaps?: readonly string[];
  readonly paramsJson?: string;
}

export interface SetBotRouteStepsBody {
  readonly routineKey?: string;
  readonly steps: readonly SetBotRouteStepInput[];
}

export interface InboxDismissResult {
  dismissed: number;
  ids: string[];
  kept: number;
}

export interface InboxRestoreResult {
  restored: number;
  ids: string[];
}

/**
 * Everything the UI asks of the server. Two implementations: `createHttpClient` (fetch +
 * WebSocket against the real server) and `createMockClient` (rich fixtures, scripted live
 * events). Screens only ever talk to this interface.
 */
export interface UnknownDraftIdentity {
  readonly unknown: true;
  readonly instanceId: string;
  readonly fingerprint: string;
}

export type DraftIdentityResult =
  | { readonly scope: DraftScope; readonly instanceId: string }
  | UnknownDraftIdentity;

export interface PolicyEvaluateInput {
  provider?: string;
  surface?: PolicySurface;
  projectId?: string | null;
  role?: string;
  model?: string | null;
  accountId?: string | null;
  autonomy?: AutonomyLevel;
  planMode?: boolean;
  automationId?: string;
  parentSessionId?: string;
}

export interface CodeDenClient extends AfCompositionsApi {
  readonly kind: "http" | "mock";
  readonly draftIdentity?: {
    readonly origin: string;
    read(signal: AbortSignal, onUnauthorized: () => void): Promise<DraftIdentityResult | null>;
  };

  // Realtime (§6): snapshot, then subscribe from its seq.
  getSnapshot(): Promise<Snapshot>;
  /**
   * A session's transcript: the whole session, or with `query.turns` its latest root turns
   * (`before` pages back, `item` reaches back to an item).
   */
  getSessionSnapshot(
    sessionId: string,
    query?: SessionSnapshotQuery,
    opts?: { signal?: AbortSignal },
  ): Promise<SessionSnapshot>;
  /**
   * Subscribe to the live event stream (domain events; the mock also sends agent events).
   * Calling it again replaces the subscription. Returns an unsubscribe function.
   */
  subscribe(fromSeq: number, onMessage: (msg: UiServerMessage) => void): () => void;

  /** Live connection state of the realtime socket. Returns an unsubscribe function. */
  onConnectionChange(listener: (state: "connecting" | "open" | "closed") => void): () => void;
  clearConnectionId?: () => void;

  // Sessions and turns.
  getSessionDetail(sessionId: string): Promise<SessionDetail>;
  /**
   * These sessions, archived or not (at most `SESSION_LOOKUP_MAX` ids); ids that don't exist
   * are left out. For the sessions views need that the snapshot no longer carries (§6).
   */
  getSessions(sessionIds: readonly string[]): Promise<Session[]>;
  /**
   * A page of a project's archived agent sessions, most recently archived first. The snapshot
   * carries only the recent ones (§6).
   */
  listArchivedSessions(
    projectId: string,
    query?: ArchivedSessionsQueryInit,
  ): Promise<ArchivedSessionsPage>;
  /**
   * The output the server stored for a tool call, for when the transcript's copy was cut
   * (`output.truncated`): large outputs are fetched on demand, not pushed (§6).
   */
  getToolOutput(sessionId: string, itemId: string): Promise<ToolOutputResponse>;
  sendMessage(
    sessionId: string,
    input: UserInputInit,
    mode: SendMode,
    opts?: { materialRef?: MaterialRef; clientMessageId?: string; serviceTier?: string | null },
  ): Promise<void>;
  interrupt(sessionId: string): Promise<void>;
  readonly restartResume?: RestartResumeApi;
  cancelLimitResume?(
    sessionId: string,
    body: CancelLimitResumeRequest,
  ): Promise<LimitResumeMutationResponse>;
  changeLimitResume?(
    sessionId: string,
    body: ChangeLimitResumeRequest,
  ): Promise<LimitResumeMutationResponse>;
  stopSubagent(sessionId: string, body: StopSubagentRequest): Promise<StopSubagentResponse>;
  /**
   * "Compact now": the next turn starts from a handoff of the conversation. A running turn is
   * interrupted and the waiting messages then go out in order. Rejects with 409 when archived.
   */
  compactSession(sessionId: string, body?: { focus?: string }): Promise<CompactSessionResponse>;
  respond(sessionId: string, requestId: string, response: RuntimeResponse): Promise<void>;
  startSession(input: StartSessionRequestInit): Promise<StartSessionResponse>;
  sessionPolicy?: {
    evaluate(
      input: PolicyEvaluateInput,
      opts?: { signal?: AbortSignal },
    ): Promise<ExecutionDecision>;
    candidates(): Promise<{ provider: string; model: string; account: string }[]>;
    installOriginRecovery?: {
      inspect(opts?: { signal?: AbortSignal }): Promise<InstallOriginRecoveryInspection>;
      confirm(input: {
        confirm: true;
        expectedGeneration: number;
      }): Promise<InstallOriginRecoveryReport>;
    };
  };
  starterIssues?: {
    list(projectId: string, opts?: { limit?: number }): Promise<StarterIssuesListResponse>;
    revalidate(
      projectId: string,
      issueNumber: number,
      opts?: { repo?: string; forSend?: boolean },
    ): Promise<StarterIssueRevalidationResponse>;
  };
  projectMaterials?: {
    list(
      projectId: string,
      opts?: { limit?: number; q?: string },
      callOpts?: { signal?: AbortSignal },
    ): Promise<ProjectMaterialsListResponse>;
    preview(
      projectId: string,
      materialId: string,
      opts?: { forSend?: boolean },
    ): Promise<ProjectMaterialPreviewResponse>;
  };
  recall?: {
    searchOwner(req: TranscriptSearchRequest): Promise<OwnerTranscriptSearchResponse>;
    source(sessionId: string, itemId: string): Promise<OwnerItemSource>;
    listMemories(opts?: {
      projectId?: string;
      excludeMemoryIds?: readonly string[];
    }): Promise<RecallMemoryListResponse>;
    approveMemory(body: ApproveRecallMemoryRequest): Promise<ApproveRecallMemoryResponse>;
    revokeMemory(memoryId: string): Promise<RevokeRecallMemoryResponse>;
  };
  stopSession(sessionId: string): Promise<"pending" | undefined>;
  /**
   * A new session that continues this one's conversation (the provider's fork) in a new
   * worktree started from its latest checkpoint (§9). The source is left as it is.
   */
  forkSession(sessionId: string, req?: ForkSessionRequest): Promise<ForkSessionResponse>;
  previewFork(
    sessionId: string,
    req?: ForkPreviewRequest,
    opts?: { signal?: AbortSignal },
  ): Promise<ForkPreviewResponse>;
  confirmFork(sessionId: string, req: ForkConfirmRequest): Promise<ForkSessionResponse>;
  /**
   * A new session, on any provider, with this one's code as a fork has it and a brief of its
   * work as its first message instead of the conversation (§9). The source is left as it is.
   */
  handoffSession(sessionId: string, req: HandoffSessionRequest): Promise<HandoffSessionResponse>;
  contextHandoffSession(
    sessionId: string,
    req: ContextHandoffRequest,
  ): Promise<ContextHandoffResponse>;
  /**
   * Review a session's changes (§9): a new read-only session, on the chosen provider, with its
   * code and a review brief. The source is unchanged.
   */
  reviewSession(sessionId: string, req: ReviewSessionRequest): Promise<ReviewSessionResponse>;
  /** Start a read-only side chat beside any non-side-chat session (`/btw`, `/side`). */
  startSideChat(sessionId: string, req?: StartSideChatRequest): Promise<StartSideChatResponse>;
  promoteSession(
    sessionId: string,
    req: PromoteSessionRequestInit,
  ): Promise<PromoteSessionResponse>;
  /**
   * The session's transcript as Markdown, with a file name, to copy or download and share
   * outside CodeDen (§13). Every thread is included; reasoning, tool output and diffs aren't.
   */
  exportSession(sessionId: string): Promise<SessionTranscriptExport>;
  /** Hide a session and remove its worktree (§9); `force` drops uncommitted changes. */
  archiveSession(
    sessionId: string,
    opts?: { force?: boolean; workTasks?: "stop" },
  ): Promise<ArchiveSessionResult>;
  getSessionWorkTasks(
    sessionId: string,
  ): Promise<import("@codeden/contracts").WorkTasksView | null>;
  unarchiveSession(sessionId: string): Promise<Session>;
  deleteSession(
    sessionId: string,
    opts?: { cascadeSchedules?: boolean; expectedSchedulesRevision?: string },
  ): Promise<DeleteSessionResponse>;
  getSessionWorktreeRemoval(sessionId: string): Promise<WorktreeRemovalTarget>;
  removeSessionWorktree(
    sessionId: string,
    request: RemoveSessionWorktreeRequest,
  ): Promise<RemoveSessionWorktreeResponse>;
  /** Change model, effort or title; model and effort apply from the next turn. */
  updateSession(sessionId: string, patch: UpdateSessionRequest): Promise<Session>;
  setSessionAccount(
    sessionId: string,
    accountId: string,
    opts?: { expectedVersion?: number; startNewSession?: boolean },
  ): Promise<Session>;
  /** Messages waiting behind a running turn: list, edit, delete, send now. */
  readonly queue: QueueApi;
  /** Full-text search over every transcript, archived sessions included (§13). */
  searchTranscripts(req: TranscriptSearchRequest): Promise<TranscriptSearchResponse>;

  // Conflicts (§8.4): persisted start requests that matched running work.
  listConflicts(query?: { projectId?: string }): Promise<ConflictRecord[]>;
  /** The decision, plus `start` to start that request instead of the saved one. */
  resolveConflict(
    conflictId: string,
    request: ResolveConflictRequestInit,
  ): Promise<ResolveConflictResponse>;

  // Inbox (§11.1).
  resolveInbox(itemId: string, resolution: InboxResolution): Promise<InboxItem>;
  /**
   * Run a failed run's session again on its provider. Rejects with the reason (and fix) when
   * the provider can't run, or with the new error when it fails again (the item then counts
   * one more attempt); resolves with the resolved item when it starts.
   */
  retryInbox(itemId: string): Promise<InboxItem>;
  dismissInbox(itemIds: string[]): Promise<InboxDismissResult>;
  restoreInbox(itemIds: string[]): Promise<InboxRestoreResult>;

  // Projects, automations (§10), factory.
  createProject(input: CreateProjectRequest): Promise<CreateProjectResponse>;
  createEmptyProject(input: CreateEmptyProjectRequest): Promise<CreateEmptyProjectResponse>;
  cloneProject(input: CloneProjectRequest): Promise<CloneProjectResponse>;
  /** Rename, change defaults, or pin and unpin a project (§13). */
  updateProject(projectId: string, patch: UpdateProjectRequest): Promise<Project>;
  /**
   * Where agent sessions can run (`docs/remote-runners.md` §5), each backend with the reason it
   * can't be used; with `projectId`, also whether that project may use it.
   */
  executionBackends(query?: {
    projectId?: string;
    refresh?: boolean;
  }): Promise<ExecutionBackendsResponse>;
  /**
   * Save the manual project order (§13): every non-archived project id, exactly once.
   * Resolves with the projects in their new order.
   */
  reorderProjects(projectIds: string[]): Promise<Project[]>;
  /**
   * Detect the project folder's git checkout and GitHub remote again (§9): a folder that gained
   * a GitHub `origin` becomes a GitHub project. The project change also arrives as an event.
   */
  refreshProject(projectId: string): Promise<RefreshProjectResponse>;
  /** Make a GitHub project local-only, once its folder no longer has a GitHub `origin`. */
  disconnectGithub(projectId: string): Promise<DisconnectGithubResponse>;
  /**
   * Archive a project (§13): it leaves the project list, its automations and factory loop stop,
   * and the worktrees of its sessions that aren't working are cleaned up. Nothing in the
   * project's folder changes. Adding the same folder again restores the project. The removal
   * also arrives as a `project.archived` event. Refused (409 `project_has_active_sessions`)
   * while a session of the project is working or about to (`ACTIVE_SESSION_STATUSES`).
   */
  archiveProject(projectId: string, opts?: { workTasks?: "stop" }): Promise<void>;
  readonly automations: AutomationsApi;
  /** Autonomy modes, the vision, the factory panel and kill switches (§10.1, experimental). */
  readonly factory: FactoryApi;

  afOp(op: string, body?: unknown): Promise<AfOperationResult>;
  retryAfAttach(input: AfAttachRetryRequest): Promise<AfAttachRetryResponse>;
  getHealth(): Promise<HealthResponse>;
  getHostStatus(): Promise<HostStatusResponse>;
  resumeHost(): Promise<HostResumeResponse>;
  readonly incidents: IncidentsApi;
  readonly qa: QaApi;
  readonly studios: StudiosApi;
  readonly decisionMetrics: DecisionMetricsApi;
  readonly diagnostics: DiagnosticsApi;
  readonly mobileAccess: MobileAccessApi;
  readonly remoteWork?: RemoteWorkApi;
  readonly secretRequests: SecretRequestsApi;
  readonly prFeedbackFix: PrFeedbackFixApi;
  readonly turnTiming: TurnTimingApi;
  readonly worktreeConflicts: WorktreeConflictsApi;
  readonly botBackups: BotBackupsApi;
  readonly selfImprovement: SelfImprovementApi;

  // Settings.
  updateSettings(patch: SettingsPatch): Promise<Settings>;
  getFeatureStatus(): Promise<FeatureStatusResponse>;
  /** OS keychain secrets (API keys). Values are never echoed back. */
  readonly secrets: SecretsApi;
  /** Network access (§15.1): on/off, the password, signed-in devices. */
  readonly network: NetworkApi;
  /** Sign-in for remote devices (§15.1). */
  readonly auth: AuthApi;

  // First-run setup (§14).
  /** Detection results; `refresh` re-runs every check instead of using the cache. */
  getSetupStatus(opts?: { refresh?: boolean }): Promise<SetupStatus>;
  getProviderCliUpdate(providerId: string): Promise<ProviderCliUpdateStatus>;
  triggerProviderCliUpdate(providerId: string): Promise<ProviderCliUpdateTriggerResponse>;
  /** The npm registry version check and self-update state (`settings.updates.mode`). */
  getUpdates(opts?: { refresh?: boolean }): Promise<UpdateStatus>;
  /** One-click self-update: install, restart, roll back, release notes (§16). */
  readonly updates: UpdatesApi;
  readonly completionChecks: CompletionChecksApi;
  loginCommand(tool: LoginToolId): Promise<LoginCommandResponse>;
  /** Ask a provider for its models again (a model was released, the CLI was updated). */
  refreshModels(providerId: string): Promise<RefreshModelsResponse>;
  /**
   * The conversations CodeDen started that a provider's own apps still list as the user's
   * history (`capabilities.vendorHistory`). Changes nothing.
   */
  getProviderHistory(providerId: string): Promise<ProviderHistoryResponse>;
  /** Hide those conversations (archived, not deleted), after the user confirmed the list. */
  hideProviderHistory(providerId: string): Promise<HideProviderHistoryResponse>;
  /** Claude Code support: the Claude Agent SDK, installed on demand into `<home>/deps`. */
  getClaudeSdkStatus(): Promise<ClaudeSdkStatus>;
  /** Start (or join) the Claude Code support install; poll `getClaudeSdkStatus` for progress. */
  installClaudeSdk(): Promise<ClaudeSdkStatus>;
  completeSetup(): Promise<void>;
  listDirectory(path: string | null, opts?: { showHidden?: boolean }): Promise<FsListResponse>;

  // Workbench (§12).
  getDiff(sessionId: string, scope: DiffScope): Promise<SessionDiffResult>;
  restoreFiles(sessionId: string, req: RestoreFilesRequest): Promise<RestoreFilesResponse>;
  gitStatus(sessionId: string): Promise<GitStatusResponse>;
  gitCommit(sessionId: string, req: GitCommitRequest): Promise<GitCommitResponse>;
  gitPush(sessionId: string, req: GitPushRequest): Promise<GitPushResponse>;
  listFiles(sessionId: string): Promise<SessionFileList>;
  readFile(sessionId: string, path: string): Promise<SessionFileContent>;
  searchMentions(
    sessionId: string,
    query: string,
    signal?: AbortSignal,
  ): Promise<MentionCandidate[]>;
  /** The session's `/` commands and skills for the composer, sorted by name. */
  listSlashCommands(
    sessionId: string,
    signal?: AbortSignal,
    provider?: string,
  ): Promise<SlashCommand[]>;
  /** `@` mention candidates from the project folder, for the New session draft. */
  searchProjectMentions(
    projectId: string,
    query: string,
    signal?: AbortSignal,
  ): Promise<MentionCandidate[]>;
  /** The `/` commands and skills `provider` would load in the project (the New session draft). */
  listProjectSlashCommands(
    projectId: string,
    provider: string,
    signal?: AbortSignal,
  ): Promise<SlashCommand[]>;
  /** Global `/` commands and skills for Home / role drafts before a session exists. */
  listGlobalSlashCommands?(provider?: string, signal?: AbortSignal): Promise<SlashCommand[]>;
  /** The project's checks a new session would freeze (§9 Project checks), for the draft. */
  listProjectChecks(projectId: string): Promise<ProjectCheck[]>;
  getProjectReviewOutcomes?(
    projectId: string,
    signal?: AbortSignal,
  ): Promise<ProjectReviewOutcomes>;
  openTerminal(opts: OpenTerminalOptions): TerminalChannel;
  /** The session browser: live viewer socket, tabs, navigation, dev servers (§12.2). */
  readonly browser: BrowserApi;
  /** URL for an artifact's bytes (screenshots, generated images, attachments). */
  artifactUrl(artifactId: string): string;
  /**
   * "Load image" on a remote image in Markdown (#341): an address on the server that fetches
   * exactly `url`, once. Ask again for each click; never build it from a URL in the page.
   */
  remoteImageUrl(url: string): Promise<string>;
  /** Compress a final message for read-aloud with the utility model (§11.3). */
  speechSummary(text: string, signal?: AbortSignal): Promise<SpeechSummaryResponse>;

  // Agent configuration (§12.4), image generation (§12.5), cloud voice (§11.3).
  readonly agentConfig: AgentConfigApi;
  readonly mcpMarketplace: McpMarketplaceApi;
  readonly images: ImagesApi;
  readonly voice: VoiceApi;

  // Orchestration (§8) and GitHub (§9).
  readonly orchestration: OrchestrationApi;
  readonly github: GithubApi;

  listProviderBindings(): Promise<ProviderBinding[]>;
  upsertProviderBinding(
    bindingId: string,
    body: UpsertProviderBindingBody,
  ): Promise<ProviderBinding>;
  previewProviderBinding(
    bindingId: string,
    body: UpsertProviderBindingBody,
  ): Promise<BotAnswerChange[]>;
  previewBotBinding(botId: string, body: SwitchBotBindingBody): Promise<BotAnswerChange[]>;
  switchBotBinding(botId: string, body: SwitchBotBindingBody): Promise<void>;
  listBotRouteSteps(botId: string, routineKey?: string): Promise<BotRouteStepRecord[]>;
  setBotRouteSteps(botId: string, body: SetBotRouteStepsBody): Promise<BotRouteStepRecord[]>;
  readonly providerAccounts: ProviderAccountsApi;
}
