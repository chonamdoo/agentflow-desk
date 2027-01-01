import type {
  AgentConfigCliDiff,
  AgentConfigDeleteResponse,
  AgentConfigDiff,
  AgentConfigFileContent,
  AgentConfigFileDiffRequest,
  AgentConfigFileLocator,
  AgentConfigFileWriteRequest,
  AgentConfigListQuery,
  AgentConfigListResponse,
  AgentConfigWriteResponse,
  AgentSkillListResponse,
  AnySecretKey,
  BrowserDecisionCommand,
  BrowserHistoryRequest,
  BrowserInput,
  BrowserNavigateResponse,
  BrowserOpenResponse,
  BrowserScreencastSettings,
  BrowserServerMessage,
  BrowserTabResponse,
  BrowserViewportSize,
  DevServersResponse,
  GithubConnection,
  GithubIssueDetails,
  GithubIssuesResponse,
  GithubListQuery,
  GithubPrDetails,
  GithubPrDiff,
  GithubPrsResponse,
  GithubSyncStatus,
  HookListResponse,
  ImageEnginesResponse,
  ImageTestRequest,
  ImageTestResponse,
  LoadedAgentConfig,
  LocalSttStatus,
  MaterialRef,
  McpCustomInstallRequest,
  McpCustomPreviewTestRequest,
  McpMarketplaceCatalogResponse,
  McpMarketplaceInstallEnvelope,
  McpMarketplaceInstallRequest,
  McpMarketplaceInstallsResponse,
  McpMarketplaceInstallView,
  McpMarketplacePreviewRequest,
  McpMarketplacePreviewResponse,
  McpMarketplacePreviewTestRequest,
  McpMarketplaceRemoteRefreshRequest,
  McpMarketplaceRemoteRefreshResponse,
  McpMarketplaceToggleRequest,
  McpOAuthTokenRequest,
  McpOAuthTokenResponse,
  McpServerDiffRequest,
  McpServerListResponse,
  McpServerTarget,
  McpServerTestRequest,
  McpServerTestResult,
  McpServerUpsertRequest,
  McpServerWriteResponse,
  MergePrRequest,
  MergePrResponse,
  PlannedWorkflow,
  ProjectStatusResponse,
  RoleMessageResponse,
  SecretsStatus,
  Session,
  SessionGithubResponse,
  StartFreshRoleResponse,
  SttQuery,
  SttResponse,
  SwarmBatchDecision,
  TtsRequest,
  UserInputInit,
  VoiceListResponse,
  WhisperModelId,
} from "@codeden/contracts";

export type { AfCompositionsApi, SaveAfCompositionBody } from "./types";

/**
 * Feature APIs of the client that map one-to-one onto server routes: the session browser
 * (§12.2), agent configuration (§12.4), image generation (§12.5), cloud voice (§11.3) and
 * keychain secrets. Shapes are the contracts' own.
 */

export type BrowserConnection = "connecting" | "open" | "closed";

/** Options for the `/ws/browser` viewer socket. */
export interface BrowserChannelOptions extends BrowserScreencastSettings {
  /** Open the session's browser if it is not open yet. */
  open?: boolean;
  /**
   * This viewer is the desktop window, which shows native views itself (§17 Phase 2): opens
   * prefer native views and no frames come until `watch` (for a browser on the runner's
   * Chromium).
   */
  native?: boolean;
}

export interface BrowserFatalError {
  code: string;
  message: string;
  status?: number;
}

/** One live viewer of a session's browser (`/ws/browser`). */
export interface BrowserChannel {
  decision(command: BrowserDecisionCommand): boolean;
  onMessage(listener: (msg: BrowserServerMessage) => void): () => void;
  onFatalError?(listener: (error: BrowserFatalError) => void): () => void;
  onConnection(listener: (state: BrowserConnection) => void): () => void;
  /** Human input for the active tab (coordinates in displayed-frame space). */
  input(input: BrowserInput): void;
  watch(settings?: BrowserScreencastSettings): void;
  unwatch(): void;
  /** Open the session's browser now (optionally at `url`). */
  open(url?: string): void;
  /**
   * Report the size this viewer wants the page at; `claim` takes the viewport over from other
   * viewers. The latest size is re-sent after a reconnect.
   */
  viewport(size: BrowserViewportSize, claim?: boolean): void;
  /**
   * Answer page dialog `dialogId`: OK (`accept`) or Cancel; `promptText` is what a prompt
   * returns. Not queued while disconnected: false when it could not be sent.
   */
  dialog(dialogId: string, accept: boolean, promptText?: string): boolean;
  close(): void;
}

export interface BrowserApi {
  openChannel(sessionId: string, opts?: BrowserChannelOptions): BrowserChannel;
  /** `native`: the desktop window asks (prefer native views for a browser not open yet). */
  open(sessionId: string, url?: string, native?: boolean): Promise<BrowserOpenResponse>;
  close(sessionId: string): Promise<void>;
  newTab(sessionId: string, url?: string): Promise<BrowserTabResponse>;
  closeTab(sessionId: string, tabId: string): Promise<void>;
  activateTab(sessionId: string, tabId: string): Promise<void>;
  navigate(sessionId: string, url: string, tabId?: string): Promise<BrowserNavigateResponse>;
  history(
    sessionId: string,
    action: BrowserHistoryRequest["action"],
    tabId?: string,
  ): Promise<{ url: string }>;
  openDevServer(sessionId: string, port: number, path?: string): Promise<BrowserTabResponse>;
  devServers(probe?: number[]): Promise<DevServersResponse>;
}

export interface AgentConfigApi {
  list(query: AgentConfigListQuery): Promise<AgentConfigListResponse>;
  read(locator: AgentConfigFileLocator): Promise<AgentConfigFileContent>;
  /** Create or overwrite; `create` refuses an existing file (409 `file_exists`). */
  write(
    req: AgentConfigFileWriteRequest,
    opts?: { create?: boolean },
  ): Promise<AgentConfigWriteResponse>;
  remove(
    locator: AgentConfigFileLocator,
    opts?: { folder?: boolean },
  ): Promise<AgentConfigDeleteResponse>;
  diff(req: AgentConfigFileDiffRequest): Promise<AgentConfigDiff>;
  listMcp(projectId: string | null): Promise<McpServerListResponse>;
  upsertMcp(req: McpServerUpsertRequest): Promise<McpServerWriteResponse>;
  removeMcp(target: McpServerTarget): Promise<McpServerWriteResponse>;
  /** Preview an upsert (with `spec`) or a removal (without). */
  diffMcp(req: McpServerDiffRequest): Promise<AgentConfigDiff>;
  /** Connect to a server (the saved one, or `spec` unsaved) and list its tools. */
  testMcp(req: McpServerTestRequest): Promise<McpServerTestResult>;
  /** Hooks in the settings files of providers that have them (user, plus the project's). */
  listHooks(projectId: string | null): Promise<HookListResponse>;
  /** User skills, plus the project's, each with whether its provider's setting switches it off. */
  listSkills(projectId: string | null): Promise<AgentSkillListResponse>;
  /** What a session's provider loads from its working directory. */
  loaded(sessionId: string): Promise<LoadedAgentConfig>;
  cliDiff(): Promise<AgentConfigCliDiff>;
  syncCli(req?: AgentConfigSyncCliRequest): Promise<AgentConfigSyncCliResponse>;
}

export interface AgentConfigSyncCliRequest {
  readonly targets?: string[] | null;
}

export interface AgentConfigSyncCliOutcome {
  readonly root: string;
  readonly path: string;
  readonly status: string;
  readonly reason?: string;
  readonly backupPath?: string;
}

export interface AgentConfigSyncCliResponse {
  readonly ok: boolean;
  readonly outcomes: AgentConfigSyncCliOutcome[];
}

export interface ImagesApi {
  engines(projectId?: string | null): Promise<ImageEnginesResponse>;
  test(req: ImageTestRequest): Promise<ImageTestResponse>;
}

export interface VoiceApi {
  /** ElevenLabs voices (409 `missing_api_key` without a key). */
  voices(): Promise<VoiceListResponse>;
  /** Spoken audio (`audio/mpeg`) from the server's ElevenLabs proxy. */
  tts(req: TtsRequest, signal?: AbortSignal): Promise<Blob>;
  /** Transcribe recorded audio with a cloud engine or local Whisper (WAV for local). */
  stt(audio: Blob, query: SttQuery, signal?: AbortSignal): Promise<SttResponse>;
  /** Local Whisper: runtime and model download status on the server. */
  localStatus(): Promise<LocalSttStatus>;
  /** Start (or join) downloading the runtime and a model. */
  downloadLocalModel(id: WhisperModelId): Promise<LocalSttStatus>;
  /** Cancel a model download or delete the downloaded model. */
  deleteLocalModel(id: WhisperModelId): Promise<LocalSttStatus>;
}

export interface SecretsApi {
  status(): Promise<SecretsStatus>;
  set(key: AnySecretKey, value: string): Promise<void>;
  remove(key: AnySecretKey): Promise<void>;
}

export type OrchestrationRole = "orchestrator" | "pm";

export interface HomeProjectRequestInput {
  content: string;
  targetProjectId?: string;
  projectName?: string;
  targetEpoch?: string;
  homeMessageId?: string;
  requestId?: string;
  whenBusy?: "queue" | "steer" | "reject";
  materialRef?: MaterialRef;
}

export interface ConfirmHomeProjectRequestInput {
  content: string;
  targetProjectId: string;
  targetEpoch: string;
}

export interface HomeProjectCandidate {
  projectId: string;
  projectName: string;
  targetEpoch: string;
}

export interface HomeProjectChoiceSurface {
  catalogId: string;
  root: string;
  components: unknown[];
  dataModel: Record<string, unknown>;
  [key: string]: unknown;
}

export interface HomeProjectDeliveredResult {
  kind: "delivered";
  bindingId: string;
  homeMessageId: string;
  projectId: string;
  sessionId: string;
  wake?: Record<string, unknown>;
  turn?: Record<string, unknown>;
}

export interface HomeProjectAmbiguousResult {
  kind: "ambiguous_project_target";
  bindingId: string;
  homeMessageId: string;
  reason: string;
  candidates: HomeProjectCandidate[];
  wakes: number;
  a2ui?: HomeProjectChoiceSurface;
}

export type HomeProjectRequestResult = HomeProjectDeliveredResult | HomeProjectAmbiguousResult;

export type SwarmBatchState =
  | "proposed"
  | "active"
  | "partial_failure"
  | "conflict"
  | "completed"
  | "rejected";

export type SwarmBatchListFilter =
  | "all"
  | "active"
  | "partial_failure"
  | "conflict"
  | "completed"
  | "rejected";

export type SwarmBatchSliceStatus =
  | "proposed"
  | "running"
  | "done"
  | "merged"
  | "failed"
  | "withdrawn"
  | "cancelled"
  | "unknown";

export interface SwarmBatchSliceDetail {
  ref: string;
  composition?: PlannedWorkflow | null;
  sliceId: string;
  attemptCount: number;
  state: string;
  status: SwarmBatchSliceStatus;
  task?: string;
  ownedPaths: string[];
  acceptanceCommand: string;
  provider: string;
  model: string;
  observedModel?: string | null;
  modelObservationStatus?: string;
  effort: string | null;
  afRunId: string | null;
  boardProvider?: string | null;
  boardCardState?: string | null;
  boardDesired?: string | null;
  completedAt?: string | null;
  declaredOwnedPaths?: string[];
  actualChangedPaths?: string[];
  scopeMatchesApproved?: boolean;
  scopeDrift?: unknown[];
  includedInIntegration?: boolean;
  retryable: boolean;
}

export interface SwarmBatchScopeStatus {
  conflicts: unknown[];
  scopeDrift: unknown[];
  completionWithheld: boolean;
  degraded: string | null;
}

export interface SwarmBatchIntegrationSummary {
  ready: boolean;
  completionWithheld: boolean;
  includedSliceIds: string[];
  excludedCancelledSliceIds: string[];
  runningSliceIds: string[];
  failedSliceIds: string[];
  unknownSliceIds: string[];
}

export interface SwarmBatchDetail {
  batchId: string;
  planSha: string;
  state: SwarmBatchState;
  baseOid: string;
  boardAvailable?: boolean;
  approvedAt?: string | null;
  consumedAt?: string | null;
  createdAt?: string;
  updatedAt?: string;
  slices: SwarmBatchSliceDetail[];
  scope?: SwarmBatchScopeStatus;
  integration?: SwarmBatchIntegrationSummary;
  warnings?: SwarmBatchWarning[];
}

export interface SwarmBatchWarning {
  code: string;
  message: string;
  unblock: string | null;
}

export interface SwarmBatchListResponse {
  batches: SwarmBatchDetail[];
}

export interface SwarmBatchRetrySliceOutcome {
  sliceId: string;
  state: string;
  afRunId: string | null;
  requestId?: string;
}

export interface SwarmBatchRetryResponse {
  slices: SwarmBatchRetrySliceOutcome[];
  retried: SwarmBatchRetrySliceOutcome[];
  preserved: SwarmBatchRetrySliceOutcome[];
  unknown: SwarmBatchRetrySliceOutcome[];
  excludedCancelled: SwarmBatchRetrySliceOutcome[];
  dispatchError?: { code: string; message: string };
}

export interface SwarmBatchRevisedSlice {
  ref: string;
  task: string;
  ownedPaths: string[];
  acceptanceCommand: string;
  provider: string;
  model: string;
}

/** `/api/orchestration/*`: the orchestrator and PM chats, digests and notices. */
export interface OrchestrationApi {
  reviseBatch(
    projectId: string,
    batch: Pick<SwarmBatchDetail, "batchId" | "planSha" | "baseOid">,
    slices: readonly SwarmBatchRevisedSlice[],
  ): Promise<void>;
  listBatches(
    projectId: string,
    opts?: { state?: SwarmBatchListFilter; limit?: number },
  ): Promise<SwarmBatchListResponse>;
  inspectBatch(projectId: string, batchId: string): Promise<SwarmBatchDetail>;
  decideBatch(
    projectId: string,
    batchId: string,
    planSha: string,
    decision: "approve" | "reject",
    shown?: { readonly compositionsShown: true },
  ): Promise<SwarmBatchDecision>;
  retryBatch(
    projectId: string,
    batchId: string,
    planSha: string,
    sliceRefs: readonly string[],
  ): Promise<SwarmBatchRetryResponse>;
  /** Create the role session if it does not exist yet (the PM needs `projectId`). */
  ensure(role: OrchestrationRole, projectId: string | null): Promise<Session | null>;
  /** Send to the orchestrator or a project's PM; creates the session on first use. */
  send(
    role: OrchestrationRole,
    projectId: string | null,
    input: UserInputInit,
    whenBusy?: "queue" | "steer" | "reject",
    opts?: { clientMessageId?: string },
  ): Promise<RoleMessageResponse>;
  sendHomeProjectRequest(req: HomeProjectRequestInput): Promise<HomeProjectRequestResult>;
  confirmHomeProjectRequest(
    bindingId: string,
    req: ConfirmHomeProjectRequestInput,
  ): Promise<HomeProjectRequestResult>;
  /**
   * "Start fresh": archive the role session `sessionId` (read-only, kept) and start a new one on
   * the provider and model the settings name. 409 while a turn runs or a question is open.
   */
  startFresh(
    role: OrchestrationRole,
    projectId: string | null,
    sessionId: string,
  ): Promise<StartFreshRoleResponse>;
  projectStatus(projectId: string): Promise<ProjectStatusResponse>;
}

export type GithubState = GithubListQuery["state"];

/** `/api/github/connection`, `/api/projects/:id/github/*`, `/api/prs/:id`, session GitHub. */
export interface McpMarketplaceApi {
  catalog(): Promise<McpMarketplaceCatalogResponse>;
  installs(): Promise<McpMarketplaceInstallsResponse>;
  preview(req: McpMarketplacePreviewRequest): Promise<McpMarketplacePreviewResponse>;
  previewTest(req: McpMarketplacePreviewTestRequest): Promise<McpServerTestResult>;
  install(req: McpMarketplaceInstallRequest): Promise<{ install: McpMarketplaceInstallView }>;
  testInstall(
    installId: string,
  ): Promise<{ install: McpMarketplaceInstallView; result: McpServerTestResult }>;
  toggleInstall(
    installId: string,
    patch: McpMarketplaceToggleRequest,
  ): Promise<{ install: McpMarketplaceInstallView }>;
  uninstall(installId: string): Promise<{ uninstalled: true; installId: string }>;
  refreshRemote(
    req: McpMarketplaceRemoteRefreshRequest,
  ): Promise<McpMarketplaceRemoteRefreshResponse>;
  testCustom(req: McpCustomPreviewTestRequest): Promise<McpServerTestResult>;
  installCustom(req: McpCustomInstallRequest): Promise<McpMarketplaceInstallEnvelope>;
  saveOAuthToken(installId: string, req: McpOAuthTokenRequest): Promise<McpOAuthTokenResponse>;
  refreshOAuthToken(installId: string): Promise<void>;
}

export interface GithubApi {
  connection(): Promise<GithubConnection>;
  issues(projectId: string, state?: GithubState): Promise<GithubIssuesResponse>;
  prs(projectId: string, state?: GithubState): Promise<GithubPrsResponse>;
  /** One issue, fresh from GitHub, with its latest comments. */
  issue(projectId: string, number: number): Promise<GithubIssueDetails>;
  sync(projectId: string): Promise<GithubSyncStatus>;
  /** `prId` is `<projectId>:<number>` (`githubPrId`). */
  pr(prId: string): Promise<GithubPrDetails>;
  /** Every changed file of a PR with its patch, at the PR's current head. */
  prDiff(prId: string): Promise<GithubPrDiff>;
  merge(prId: string, req: { sha: string } & Partial<MergePrRequest>): Promise<MergePrResponse>;
  session(sessionId: string): Promise<SessionGithubResponse>;
}
