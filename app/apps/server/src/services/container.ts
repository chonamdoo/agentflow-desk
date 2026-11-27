import { homedir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { type HostMode, messageFrom, type Session } from "@codeden/contracts";
import { createImageEngineRegistry, type ImageEngineRegistry } from "@codeden/providers";
import { createAfInvoker } from "../af/invoke";
import { type AfLegacyRouteGuard, DEFAULT_AF_LEGACY_GUARD } from "../af/legacy-guard";
import { resolveAfRoleScope } from "../af/pm-af";
import { AfPrObserver } from "../af/pr-observer";
import { ProjectionDb } from "../af/projection-db";
import type { AfInvokerLike } from "../af/routes-table";
import { createAfRuntime } from "../af/runtime";
import {
  type AfdeskFlagOverrides,
  type AfdeskFlags,
  type AfdeskRoleFlags,
  createLiveAfdeskFlags,
  isAfdeskFeatureEnabled,
  resolveAfdeskRoleFlags,
} from "../afdesk-flags";
import type { Db } from "../db/client";
import type { EventStore } from "../events/store";
import { noSandboxes, type SandboxService } from "../execution/sandboxes";
import type { ExtensionHost } from "../extensions/host";
import { type McpExtensionMethodHandler, ToolRegistry } from "../mcp/registry";
import { McpTokenStore } from "../mcp/tokens";
import { allTools } from "../mcp/tools";
import { wrapBrowserToolsWithCommitGate } from "../mcp/tools/browser";
import {
  type BrowserTargetBinding,
  type ComputerBrowserStep,
  ComputerCommitGate,
  computeBrowserTargetBinding,
  createComputerCommitTool,
} from "../mcp/tools/computer-commit-gate";
import type { HomePaths } from "../paths";
import type { BotRealtimeBroadcaster } from "../realtime/bot-events";
import type { SettingsStore } from "../settings-store";
import { StudioStore } from "../studios/studio-store";
import { AgentConfigService } from "./agent-config/agent-config-service";
import { reportedCommands } from "./agent-config/slash-commands";
import { ArtifactService } from "./artifacts";
import { AutomationService, type AutomationServiceDeps } from "./automations/automation-service";
import {
  BackgroundRunPower,
  createFailClosedPowerStateProvider,
  type PowerStateProvider,
} from "./automations/power-gate";
import { BrowserService } from "./browser/browser-service";
import { badRequest } from "./errors";
import { type Exec, runTool } from "./exec";
import { type FactoryOptions, FactoryService } from "./factory/factory-service";
import { type FactoryGithub, GithubFactoryPort } from "./factory/github-port";
import { FILE_RESET_NOTICES, reportFileReset } from "./file-reset-notice";
import { ConfigFiles } from "./files/config-files";
import { createGitBroker, type GitBroker } from "./git-broker";
import { GithubService, type GithubServiceDeps } from "./github/github-service";
import { projectTrustedAuthors } from "./github/review-trust";
import { ImageService } from "./images/image-service";
import { InboxService } from "./inbox-service";
import { RunFailedSettler } from "./inbox-settle";
import { McpMarketplaceService } from "./mcp-marketplace/installer-service";
import { McpVaultStore } from "./mcp-marketplace/vault-store";
import { GithubServicePort } from "./orchestration/github-port";
import {
  type OrchestrationOptions,
  OrchestrationService,
} from "./orchestration/orchestration-service";
import type { AutomationPort, GithubPort } from "./orchestration/ports";
import { afProjectView } from "./projects/af-projects";
import { ProjectService } from "./projects/project-service";
import { ProjectRedetector } from "./projects/redetector";
import { ProviderAccountService } from "./providers/account-service";
import { ProviderHistoryService } from "./providers/history";
import { QuotaCooldownRegistry } from "./routing/quota-cooldown";
import { QuotaFailoverCoordinator } from "./routing/quota-failover";
import {
  isRemoteRunner,
  type RunnerPort,
  type RunnerRouter,
  redetectProviders,
  singleRunner,
} from "./runner-port";
import type { SecretStore } from "./secrets";
import { AutoRetry, type AutoRetryDeps } from "./sessions/auto-retry";
import { ChecksLoop } from "./sessions/checks-loop";
import { GeneratedImages } from "./sessions/generated-images";
import { SessionLauncher } from "./sessions/launcher";
import { SessionLifecycle } from "./sessions/lifecycle";
import { Outbox } from "./sessions/outbox";
import { PrFeedbackService } from "./sessions/pr-feedback";
import { QuestionBroker } from "./sessions/questions";
import { QueueService } from "./sessions/queue";
import { SessionRecovery } from "./sessions/recovery";
import { SessionRepo } from "./sessions/repo";
import { SessionService } from "./sessions/session-service";
import { UnwatchedApprovals, type UnwatchedApprovalsDeps } from "./sessions/unwatched-approvals";
import { WorktreeCleanup, type WorktreeCleanupDeps } from "./sessions/worktree-cleanup";
import { ClaudeSdkService } from "./setup/claude-sdk";
import { SetupService } from "./setup/setup-service";
import { execLocate, type Locate } from "./setup/tool-lookup";
import { DesktopUpdateService } from "./updates/desktop";
import { notesSources, updateRegistry } from "./updates/registry";
import { type SelfUpdateHost, UpdateService, type Updates } from "./updates/service";
import { billingFromSetup } from "./usage/billing";
import { UsageService } from "./usage/usage-service";
import { ProviderUtilityService, runnerOneShot, type UtilityService } from "./utility";
import { LocalSttService, type LocalSttServiceDeps } from "./voice/local/local-stt-service";
import { VoiceService } from "./voice/voice-service";
import { WorkbenchService } from "./workbench/workbench-service";
import { remoteWorkspaceFs, type WorkspaceFs, workspaceFsFor } from "./workspace-fs/workspace-fs";

export interface ServicesOptions {
  db: Db;
  botDb?: DatabaseSync;
  botBroadcaster?: BotRealtimeBroadcaster;
  mcpExtensionDispatcher?: McpExtensionMethodHandler;
  store: EventStore;
  settings: SettingsStore;
  paths: HomePaths;
  /** The home runner: provider detection, utility jobs, orchestrator and PMs. */
  runner: RunnerPort;
  /** Routes each session to its own runner (`docs/remote-runners.md` §8); default: `runner`. */
  runners?: RunnerRouter;
  /** Clone URLs and brokered git credentials for sandbox runners (§9); tests inject one. */
  gitBroker?: GitBroker;
  /**
   * Containers for projects whose sessions run in them (`docs/remote-runners.md` §8); made by
   * the server next to its runner hub. Without it every project runs locally.
   */
  sandboxes?: SandboxService;
  secrets: SecretStore;
  exec?: Exec;
  /** Finds claude, codex and gh for the setup checks (tests fake it with `exec`). */
  locate?: Locate;
  /** Picks up PATH changes before a setup re-check (tests that pin PATH pass a no-op). */
  refreshPath?: () => Promise<unknown>;
  utility?: UtilityService;
  /** Default clone location (`~/codeden-projects`). */
  projectsDir?: string;
  /** User home for provider config roots (`~/.claude`, `~/.codex`). */
  userHome?: string;
  /** How long `ask_user` waits before returning "pending" (default 4 minutes). */
  askUserWaitMs?: number;
  /** Image engines (§12.5); Codex, Gemini and OpenAI with keychain API keys by default. */
  imageEngines?: ImageEngineRegistry;
  /** Cloud voice API base URLs (tests point them at a local stub). */
  voice?: { elevenLabsBaseUrl?: string; openAiBaseUrl?: string };
  /** Local Whisper downloads and runtime (tests serve fixtures and inject a fake runtime). */
  localStt?: Pick<
    LocalSttServiceDeps,
    "fetch" | "platform" | "runtimePins" | "models" | "loadRuntime" | "idleUnloadMs"
  >;
  /** Orchestration seams and timings (§8): GitHub and automation ports, wake debounce. */
  orchestration?: OrchestrationOptions & { github?: GithubPort; automation?: AutomationPort };
  /** GitHub API transport and poll intervals (tests point them at a fake GitHub). */
  github?: Pick<GithubServiceDeps, "fetch" | "baseUrl" | "idleIntervalMs" | "activeIntervalMs">;
  /** Automation clock, scheduler timings and file rescans (tests). */
  automations?: Pick<
    AutomationServiceDeps,
    "now" | "scheduler" | "templatesDir" | "rescanMs" | "fetch"
  >;
  /** Factory loop timings and its GitHub port (§10.1; tests pass a scripted GitHub). */
  factory?: FactoryOptions & { github?: FactoryGithub };
  /** How the hosting process was started and how it restarts into another version (§16). */
  selfUpdate?: SelfUpdateHost;
  /** Update check transport (tests). */
  updates?: { fetch?: typeof fetch; intervalMs?: number };
  /** Worktree cleanup clock and sweep timings (tests). */
  worktreeCleanup?: Pick<WorktreeCleanupDeps, "now" | "intervalMs" | "initialDelayMs">;
  /** Unwatched approvals: how long they wait for the user (tests shorten it). */
  unwatchedApprovals?: Pick<UnwatchedApprovalsDeps, "waitMs" | "now">;
  /** Shorter retry waits (tests). */
  autoRetry?: Pick<AutoRetryDeps, "delaysMs" | "usageMarginMs">;
  afdeskFlags?: AfdeskFlagOverrides;
  afLegacyGuard?: AfLegacyRouteGuard;
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  afInvoker?: AfInvokerLike;
  invoker?: AfInvokerLike;
  prObserver?: AfPrObserver;
  refreshBoard?: (signal: AbortSignal) => Promise<void>;
  afRuntime?: Pick<
    Parameters<typeof createAfRuntime>[0],
    "db" | "invoker" | "getHostId" | "isProjectionReady" | "onBackoffChanged"
  >;
  allowFakeAfScope?: boolean;
  computerCommitGate?: ComputerCommitGate;
  studioStore?: StudioStore;
  powerStateProvider?: PowerStateProvider;
  hostMode?: () => HostMode;
  extensionHost?: ExtensionHost;
  getHostMode?: () => HostMode;
  log?: (message: string) => void;
}

/** Every application service, wired together. Routes and the realtime hub use these. */
export interface AppServices {
  db: Db;
  botDb?: DatabaseSync;
  botBroadcaster?: BotRealtimeBroadcaster;
  mcpExtensionDispatcher?: McpExtensionMethodHandler;
  store: EventStore;
  settings: SettingsStore;
  paths: HomePaths;
  flags: Readonly<AfdeskFlags>;
  roleFlags: Readonly<AfdeskRoleFlags>;
  afLegacyGuard?: AfLegacyRouteGuard;
  projectionDb: ProjectionDb;
  afInvoker: AfInvokerLike;
  afHostId?: () => string | Promise<string>;
  prObserver: AfPrObserver;
  afRuntime?: ReturnType<typeof createAfRuntime>;
  /** The home runner (global work). Session work goes through `runners.forSession`. */
  runner: RunnerPort;
  /** Which runner serves each session. */
  runners: RunnerRouter;
  /** Execution backends and the sandboxes of projects whose sessions run in containers. */
  sandboxes: SandboxService;
  secrets: SecretStore;
  utility: UtilityService;
  projects: ProjectService;
  /** Re-detects projects' git checkout and GitHub remote (§9): on demand, on start, after turns. */
  redetector: ProjectRedetector;
  sessionRepo: SessionRepo;
  sessions: SessionService;
  /** The queued-message tray: list, edit, delete and send-now. */
  queue: QueueService;
  lifecycle: SessionLifecycle;
  recovery: SessionRecovery;
  questions: QuestionBroker;
  mcpTokens: McpTokenStore;
  /** CodeDen's tool registry (§8.3), exposed over MCP and to API handlers. */
  tools: ToolRegistry;
  workbench: WorkbenchService;
  inbox: InboxService;
  /** Settles failed runs whose work moved on (§11.1), at startup and as work changes. */
  inboxSettler: RunFailedSettler;
  artifacts: ArtifactService;
  /** Session browsers in the runner (§12.2), for the panel and the agent tools. */
  browser: BrowserService;
  computerCommitGate: ComputerCommitGate;
  studios: StudioStore;
  backgroundPower: BackgroundRunPower;
  extensionHost?: ExtensionHost;
  /** `generate_image` engines, caps and the settings test (§12.5). */
  images: ImageService;
  /** Optional cloud text to speech and transcription (§11.3). */
  voice: VoiceService;
  /** Local Whisper: runtime and model downloads, and transcription (§11.3). */
  localStt: LocalSttService;
  /** Update checks and one-click self-update (§16; the desktop app's own updater, §17). */
  updates: Updates;
  setup: SetupService;
  /** Claude Code support: the Claude Agent SDK, installed on demand (§14). */
  claudeSdk: ClaudeSdkService;
  configFiles: ConfigFiles;
  /** Provider memory, skills, subagents and MCP servers (§12.4). */
  agentConfig: AgentConfigService;
  /** Curated MCP Marketplace installs and encrypted Vault secret store. */
  mcpMarketplace: McpMarketplaceService;
  /** Orchestrator and PM sessions, digests, notices, conflicts (§8). */
  orchestration: OrchestrationService;
  /** GitHub connection, issue/PR sync, PRs and evidence (§9). */
  github: GithubService;
  /** Usage and cost reports, budgets and rate limits (§12.6). */
  usage: UsageService;
  /** Automations: definitions, scheduler, runs and issue triage (§10). */
  automations: AutomationService;
  /** Autonomy modes and the dark-factory loop (§10.1). */
  factory: FactoryService;
  /** Session archive and worktree cleanup (§9). */
  worktreeCleanup: WorktreeCleanup;
  /** Denies approvals nobody is there to answer, so unattended work never waits forever. */
  unwatchedApprovals: UnwatchedApprovals;
  /** Images made with a provider's own tools: stored as artifacts and shown inline. */
  generatedImages: GeneratedImages;
  /** CI failures, requested changes and conflicts sent to user-started sessions' agents (§9). */
  prFeedback: PrFeedbackService;
  /** Continues agent sessions after transient failures and usage limits. */
  autoRetry: AutoRetry;
  /** "Keep going until checks pass": runs a session's frozen checks after each turn (§9). */
  checksLoop: ChecksLoop;
  /** Hides CodeDen's conversations from providers' own apps (Settings → Providers). */
  providerHistory: ProviderHistoryService;
  providerAccounts: ProviderAccountService;
  quotaFailover: QuotaFailoverCoordinator;
  userHome: string;
  /** A session's files, on the server's disk or its runner's (`docs/remote-runners.md` §10). */
  workspaceFs(session: Session): WorkspaceFs;
}

export function createServices(opts: ServicesOptions): AppServices {
  const flags = createLiveAfdeskFlags(opts.afdeskFlags, () => opts.settings.get());
  const roleFlags = resolveAfdeskRoleFlags(opts.afdeskFlags);
  const exec = opts.exec ?? runTool;
  const userHome = opts.userHome ?? homedir();
  const runners = opts.runners ?? singleRunner(opts.runner);
  const sandboxes = opts.sandboxes ?? noSandboxes(opts.db, opts.runner);
  let setup: SetupService | undefined;
  const cooldowns = new QuotaCooldownRegistry();
  const usage = new UsageService({
    db: opts.db,
    store: opts.store,
    settingsFile: join(opts.paths.home, "usage-settings.json"),
    billing: async () => (setup?.lastStatus ? billingFromSetup(setup.lastStatus) : {}),
    log: opts.log,
  });
  const providerAccounts = new ProviderAccountService({
    db: opts.db,
    home: opts.paths.home,
    secrets: opts.secrets,
    runner: opts.runner,
    usage,
    getHostMode: opts.getHostMode,
    getCooldownUntil: (accountId) => cooldowns.cooldownUntil(accountId),
  });
  const quotaFailover = new QuotaFailoverCoordinator({
    settings: () => opts.settings.get(),
    accounts: () => providerAccounts.store.list(),
    loadedProviders: () => opts.runner.providers(),
    rateLimitWindows: () => usage.rateLimitWindows(),
    cooldowns,
    store: opts.store,
  });
  const utility =
    opts.utility ??
    new ProviderUtilityService({
      settings: () => opts.settings.get(),
      oneShot: runnerOneShot(opts.runner),
      quotaFailover,
      resolveAccountEnv: (accountId) => providerAccounts.resolveAccountEnvForExecution(accountId),
    });
  const baseProjects = new ProjectService({
    db: opts.db,
    store: opts.store,
    exec,
    projectsDir: opts.projectsDir ?? join(userHome, "codeden-projects"),
  });
  const projects = new Proxy(baseProjects, {
    get(target, prop, receiver) {
      if (prop === "get") {
        return (id: string) => {
          const pdb =
            typeof opts.projectionDb === "function" ? opts.projectionDb() : opts.projectionDb;
          if (!pdb) return target.get(id);
          const view = afProjectView(
            target.list({ includeArchived: true }),
            pdb,
            opts.db,
            opts.store,
          );
          const af = view.projected(id);
          if (!af) return target.get(id);
          const stored = view.storageProject(id);
          if (stored) return { ...stored, path: af.path };
          return view.get(id) ?? target.get(id);
        };
      }
      return Reflect.get(target, prop, receiver);
    },
  });
  const sessionRepo = new SessionRepo(opts.db, opts.store);
  const artifacts = new ArtifactService(opts.db, opts.store, opts.paths.artifacts);
  const outbox = new Outbox(opts.db, opts.store);
  const mcpTokens = new McpTokenStore(opts.db);
  const questions = new QuestionBroker({
    db: opts.db,
    store: opts.store,
    waitMs: opts.askUserWaitMs,
    sendMessage: () => async (sessionId, text, by) => {
      const input = by === "pm" ? messageFrom("pm", text) : { text, attachments: [] };
      await sessions?.send(sessionId, { input, whenBusy: "queue" }, by);
    },
  });
  let sessions: SessionService | undefined;
  const inbox = new InboxService(opts.db, opts.store, () => (sessionId, requestId, response) => {
    if (!sessions) throw new Error("Session service not ready");
    return sessions.respond(sessionId, { requestId, response });
  });
  // Runners that don't share this disk clone the project and get git credentials per operation
  // (§9.2). The token is read when an operation needs it, from the GitHub connection below.
  const gitBroker =
    opts.gitBroker ??
    createGitBroker({ exec, token: async () => (await github.auth.token())?.value ?? null });
  let mcpMarketplace: McpMarketplaceService | undefined;
  const launcher = new SessionLauncher({
    repo: sessionRepo,
    projects,
    runner: opts.runner,
    runners,
    inbox,
    home: opts.paths.home,
    artifacts,
    worktreesDir: opts.paths.worktrees,
    orchestratorDir: opts.paths.orchestrator,
    tokens: mcpTokens,
    resolveAfStateRoot:
      opts.afRuntime?.invoker.resolveStateRoot ??
      (typeof opts.afInvoker === "object" ? opts.afInvoker.resolveStateRoot : undefined),
    git: gitBroker,
    sandboxes,
    tokenSaver: () => opts.settings.get().tokenSaver,
    allowFakeAfScope: opts.allowFakeAfScope,
    resolveMarketplaceMcp: async (provider) =>
      (await mcpMarketplace?.resolveRuntimeMcpForProvider(provider)) ?? [],
    resolveAccountEnv: (accountId) => providerAccounts.resolveAccountEnvForExecution(accountId),
    log: opts.log,
  });
  // Before the session service: a start in a project the start-up check hasn't reached checks it.
  const redetector = new ProjectRedetector({
    projects,
    store: opts.store,
    repo: sessionRepo,
    onGithubChanged: (projectId) => github.sync.soon(projectId, { now: true }),
    log: opts.log,
  });
  sessions = new SessionService({
    repo: sessionRepo,
    projects,
    runner: opts.runner,
    runners,
    inbox,
    artifacts,
    settings: opts.settings,
    launcher,
    outbox,
    questions,
    tokens: mcpTokens,
    utility,
    sandboxes,
    projectChecks: redetector,
    legacyGuard: opts.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD,
    home: opts.paths.home,
    resolveDefaultAccountId: (providerId) => {
      const list = providerAccounts.store
        .list()
        .filter((a) => a.enabled && !a.archivedAt && a.providerKind === providerId);
      if (list.length === 0) return undefined;
      list.sort((a, b) => a.priority - b.priority);
      return list[0]?.id;
    },
  });
  const checksLoop = new ChecksLoop({
    db: opts.db,
    store: opts.store,
    repo: sessionRepo,
    project: (id) => {
      try {
        return projects.get(id);
      } catch {
        return undefined;
      }
    },
    runnerOf: (id) => runners.forSession(id),
    send: (id, input) => sessions.send(id, { input, whenBusy: "queue" }, "codeden"),
    hasPendingMessage: (id) => sessions.hasOutbox(id) || sessions.isDelivering(id),
    log: opts.log,
  });
  sessions.setCheckRuns(checksLoop);
  const queue = new QueueService({
    outbox,
    repo: sessionRepo,
    sessions,
    artifacts,
    providers: (sessionId) => runners.forSession(sessionId).providers(),
  });
  const lifecycle = new SessionLifecycle({
    db: opts.db,
    store: opts.store,
    repo: sessionRepo,
    sessions,
    settings: opts.settings,
    utility,
    tokens: mcpTokens,
    log: opts.log,
  });
  const defaultInvoker = createAfInvoker({ home: opts.paths.home, userHome });
  const afInvoker = opts.afInvoker ?? opts.invoker ?? defaultInvoker;
  const afGlobalCwd = opts.afRuntime ? userHome : opts.paths.home;
  const github = new GithubService({
    db: opts.db,
    store: opts.store,
    projects,
    repo: sessionRepo,
    runner: opts.runner,
    runners,
    artifacts,
    inbox,
    exec,
    secrets: opts.secrets,
    invoker: afInvoker,
    afGlobalCwd,
    home: opts.paths.home,
    git: gitBroker,
    ...opts.github,
    log: opts.log,
  });
  // The factory and issue triage share it, so both trust the same issue authors.
  const factoryGithub = opts.factory?.github ?? new GithubFactoryPort(github);
  const trustedAuthors = projectTrustedAuthors(projects);
  setup = new SetupService({
    exec,
    settings: opts.settings,
    // Tests that bring their own `exec` fake every CLI; the look-up goes through it too.
    locate: opts.locate ?? (opts.exec ? execLocate(opts.exec) : undefined),
    refreshPath: opts.refreshPath,
    userHome,
    // After an install or a login is re-checked, the runner's model lists follow.
    onChecked: () => redetectProviders(opts.runner, opts.log),
  });
  const claudeSdk = new ClaudeSdkService({ depsDir: opts.paths.deps, log: opts.log });
  const localStt = new LocalSttService({
    runtimeDir: join(opts.paths.deps, "whisper"),
    modelsDir: join(opts.paths.models, "whisper"),
    settings: opts.settings,
    ...opts.localStt,
    log: opts.log,
  });
  const backgroundPower = new BackgroundRunPower(
    opts.powerStateProvider ?? createFailClosedPowerStateProvider(),
  );
  const isBotEstopActive = (): boolean => {
    if (!opts.botDb?.isOpen) return false;
    try {
      const row = opts.botDb.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
        | { readonly value?: string }
        | undefined;
      return row?.value === "1";
    } catch {
      return false;
    }
  };
  const automations = new AutomationService({
    db: opts.db,
    store: opts.store,
    settings: opts.settings,
    projects,
    sessions,
    repo: sessionRepo,
    inbox,
    orchestration: () => services.orchestration,
    github: factoryGithub,
    home: opts.paths.home,
    enabled: isAfdeskFeatureEnabled(flags, "automations"),
    isEstopped: isBotEstopActive,
    hostMode: opts.hostMode,
    checkPowerWake: () => backgroundPower.checkFullWake(),
    ...opts.automations,
    ...(opts.powerStateProvider === undefined ? { checkPowerWake: undefined } : {}),
    log: opts.log,
  });
  const resolveAfStateRoot =
    opts.afRuntime?.invoker.resolveStateRoot ??
    (typeof afInvoker === "object" ? afInvoker.resolveStateRoot : undefined);
  const projectionDb =
    (typeof opts.projectionDb === "function" ? opts.projectionDb() : opts.projectionDb) ??
    ProjectionDb.forHome(opts.paths.home);
  const orchestration = new OrchestrationService({
    db: opts.db,
    botDb: opts.botDb,
    store: opts.store,
    repo: sessionRepo,
    sessions,
    projects,
    inbox,
    settings: opts.settings,
    runner: opts.runner,
    artifacts,
    github: opts.orchestration?.github ?? new GithubServicePort(github),
    trustedAuthors,
    automation: opts.orchestration?.automation ?? automations,
    timezone: () => usage.timezone(),
    // The factory is created below; a role's fallback and the digest ask it when needed.
    readyProviders: async () =>
      (await factory.providerChoices()).flatMap((c) => (c.runnable ? [c.id] : [])),
    rateLimitWindows: () => usage.rateLimitWindows(),
    cooldowns,
    accounts: () => providerAccounts.store.list(),
    factoryLoop: (projectId) => factory.loopSummary(projectId),
    projectionDb,
    resolveAfScope: (role, projectId) =>
      resolveAfRoleScope({
        role,
        projectId,
        projects,
        projectionDb,
        resolveAfStateRoot,
      }),
    options: opts.orchestration,
    log: opts.log,
  });
  const providerHistory = new ProviderHistoryService({ db: opts.db, runner: opts.runner, runners });
  const worktreeCleanup = new WorktreeCleanup({
    repo: sessionRepo,
    projects,
    runner: opts.runner,
    runners,
    store: opts.store,
    settings: () => opts.settings.get(),
    stopSession: (id) => (sessions as SessionService).stop(id),
    sandboxes,
    inbox,
    legacyGuard: opts.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD,
    ...opts.worktreeCleanup,
    log: opts.log,
  });
  const factory = new FactoryService({
    db: opts.db,
    store: opts.store,
    projects,
    repo: sessionRepo,
    sessions,
    runner: opts.runner,
    usage,
    inbox,
    notify: (draft, wake) => orchestration.notify(draft, wake),
    settings: opts.settings,
    exec,
    github: factoryGithub,
    complete: (job, system, prompt) => utility.complete(job, system, prompt),
    archiveSession: (id) => worktreeCleanup.archive(id),
    flags,
    options: opts.factory,
    log: opts.log,
  });
  const unwatchedApprovals = new UnwatchedApprovals({
    store: opts.store,
    repo: sessionRepo,
    projects,
    inbox,
    respond: (id, req) => (sessions as SessionService).respond(id, req),
    ...opts.unwatchedApprovals,
    log: opts.log,
  });
  const prObserver =
    opts.prObserver ??
    new AfPrObserver({
      invoker: afInvoker,
      db: projectionDb,
      refreshBoard: opts.refreshBoard,
      fetch: opts.github?.fetch,
      githubToken: () => github.auth.token().then((t) => t?.value),
      invalidateGithubToken: (value) => github.auth.invalidate({ value }),
      log: opts.log,
    });
  const agentConfig = new AgentConfigService({
    home: userHome,
    projects,
    repo: sessionRepo,
    backupDir: join(opts.paths.backups, "agent-config"),
    disabledHooksFile: opts.paths.disabledHooks,
    // The proxy the session's own runner gave its agent; MCP tests stay on the home runner.
    mcpProxyUrl: (sessionId) => runners.forSession(sessionId).mcpProxyUrl(),
    runner: opts.runner,
    reportedCommands: (sessionId) => reportedCommands(opts.db, sessionId),
    isRemote: (sessionId) => isRemoteRunner(runners.forSession(sessionId)),
  });
  const mcpVault = new McpVaultStore({
    homeDir: opts.paths.home,
    hostId: process.env.HOSTNAME?.trim() || "local-host",
    secretStore: opts.secrets,
  });
  mcpMarketplace = new McpMarketplaceService({
    db: opts.db,
    botDb: opts.botDb,
    vault: mcpVault,
    runner: opts.runner,
    settings: opts.settings,
    agentConfig,
  });
  const services: AppServices = {
    db: opts.db,
    botDb: opts.botDb,
    botBroadcaster: opts.botBroadcaster,
    store: opts.store,
    settings: opts.settings,
    paths: opts.paths,
    flags,
    roleFlags,
    afLegacyGuard: opts.afLegacyGuard,
    projectionDb,
    afInvoker,
    afHostId: opts.afRuntime?.getHostId,
    prObserver,
    afRuntime: opts.afRuntime
      ? createAfRuntime({
          ...opts.afRuntime,
          runner: opts.runner,
          tokens: mcpTokens,
          launcher,
          repo: sessionRepo,
          settings: opts.settings,
          allowFakeAfScope: opts.allowFakeAfScope,
          getRunningWorkerTurnStartedAt: (projectId, run) =>
            sessionRepo.runningAfWorkerTurnStartedAt(projectId, run),
          onProgressCompleted: opts.refreshBoard
            ? () => {
                void opts.refreshBoard?.(new AbortController().signal).catch(() => undefined);
              }
            : undefined,
          onProviderBackoffHint: ({ projectId, run, retryAtSec }) => {
            const retryIso = retryAtSec > 0 ? new Date(retryAtSec * 1000).toISOString() : null;
            const nowIso = new Date().toISOString();
            inbox.put({
              id: `af:backoff-hint:${projectId}:${run}`,
              kind: "message",
              status: "open",
              priority: "low",
              notify: "factory",
              title: `실행 ${run} 프로바이더 사용량 한도 대기 중`,
              body: retryIso
                ? `예상 재개 시각(${retryIso})까지 대기 중입니다. 다른 계정으로 전환하려면 새 실행 시 자동 선택됩니다.`
                : "프로바이더 사용량 한도로 대기 중입니다.",
              projectId,
              sessionId: null,
              threadId: null,
              itemId: null,
              requestId: null,
              issue: null,
              pr: null,
              automationRunId: null,
              createdAt: nowIso,
              updatedAt: nowIso,
              resolvedAt: null,
              resolution: null,
            });
          },
          exec,
          log: opts.log,
        })
      : undefined,
    runner: opts.runner,
    runners,
    sandboxes,
    secrets: opts.secrets,
    utility,
    projects,
    redetector,
    sessionRepo,
    sessions,
    queue,
    lifecycle,
    recovery: new SessionRecovery({
      repo: sessionRepo,
      sessions,
      launcher,
      runner: opts.runner,
      runners,
      sweepVendorHistory: (runner, skip) => providerHistory.sweep(runner, skip),
      log: opts.log,
    }),
    inbox,
    inboxSettler: new RunFailedSettler({
      store: opts.store,
      repo: sessionRepo,
      inbox,
      factoryItems: (projectId) => factory.data.items(projectId),
      log: opts.log,
    }),
    artifacts,
    browser: new BrowserService({
      runner: opts.runner,
      runners,
      repo: sessionRepo,
      settings: () => opts.settings.get(),
      log: opts.log,
    }),
    computerCommitGate: opts.computerCommitGate ?? new ComputerCommitGate(),
    studios: opts.studioStore ?? new StudioStore({ home: opts.paths.home }),
    backgroundPower,
    extensionHost: opts.extensionHost,
    updates: createUpdates(opts, flags),
    images: new ImageService({
      registry: opts.imageEngines ?? defaultImageEngines(opts.secrets),
      settings: opts.settings,
      artifacts,
      repo: sessionRepo,
      usageFile: join(opts.paths.home, "image-usage.json"),
      onUsageReset: (reset) =>
        reportFileReset(reset, FILE_RESET_NOTICES.imageUsage, { store: opts.store, log: opts.log }),
      generatedDir: join(opts.paths.home, "generated"),
      remoteWorkspace: (session) => remoteWorkspaceFs({ runner: opts.runner, runners }, session),
      log: opts.log,
    }),
    voice: new VoiceService({
      secrets: opts.secrets,
      settings: opts.settings,
      local: localStt,
      ...opts.voice,
    }),
    localStt,
    setup,
    claudeSdk,
    usage,
    factory,
    worktreeCleanup,
    unwatchedApprovals,
    generatedImages: new GeneratedImages({
      db: opts.db,
      store: opts.store,
      repo: sessionRepo,
      artifacts,
      runner: opts.runner,
      runners,
      log: opts.log,
    }),
    prFeedback: new PrFeedbackService({
      store: opts.store,
      repo: sessionRepo,
      settings: () => opts.settings.get(),
      send: (id, input) => sessions.send(id, { input, whenBusy: "queue" }, "codeden"),
      trustedAuthors,
      log: opts.log,
    }),
    providerHistory,
    checksLoop,
    autoRetry: new AutoRetry({
      db: opts.db,
      store: opts.store,
      repo: sessionRepo,
      inbox,
      settings: () => opts.settings.get(),
      send: (id, input) => sessions.send(id, { input, whenBusy: "queue" }, "codeden"),
      handoff: (id, req) => (sessions as SessionService).handoff(id, req),
      quotaFailover,
      resolveAccountLabel: (accountId) =>
        providerAccounts.store.list().find((a) => a.id === accountId)?.label,
      ...opts.autoRetry,
      log: opts.log,
    }),
    configFiles: new ConfigFiles({
      projects,
      home: userHome,
      backupDir: join(opts.paths.backups, "files"),
    }),
    agentConfig,
    mcpMarketplace,
    github,
    orchestration,
    automations,
    providerAccounts,
    quotaFailover,
    userHome,
    questions,
    mcpTokens,
    workbench: new WorkbenchService({
      db: opts.db,
      repo: sessionRepo,
      runner: opts.runner,
      runners,
      projects,
      git: gitBroker,
    }),
    tools: undefined as unknown as ToolRegistry,
    workspaceFs: (session) =>
      workspaceFsFor({ runner: opts.runner, runners, home: opts.paths.home }, session),
  };
  const computerCommitTool = createComputerCommitTool({
    gate: services.computerCommitGate,
    readLiveTarget: async ({
      sessionId,
      step,
    }): Promise<Partial<BrowserTargetBinding> | undefined> => {
      const state = await services.browser.tabs(sessionId);
      if (!state.open || state.tabs.length === 0) return undefined;
      const activeTab = state.tabs.find((tab) => tab.active) ?? state.tabs[0];
      if (!activeTab?.url) return undefined;
      let parsed: URL;
      try {
        parsed = new URL(activeTab.url);
      } catch {
        return undefined;
      }
      const liveBinding = computeBrowserTargetBinding({
        ...step,
        url: parsed.toString(),
      });
      return {
        origin: liveBinding.origin,
        url: liveBinding.url,
        targetHash: liveBinding.targetHash,
        tabId: activeTab.tabId,
      };
    },
    dispatchStep: async ({ sessionId, step, destination, liveTabId }) =>
      dispatchComputerBrowserStep(
        services.browser,
        sessionId,
        step,
        destination.url.toString(),
        liveTabId,
      ),
  });
  services.tools = new ToolRegistry(
    [...wrapBrowserToolsWithCommitGate(allTools), computerCommitTool],
    services,
    opts.log,
    opts.mcpExtensionDispatcher,
  );
  return services;
}

async function dispatchComputerBrowserStep(
  browser: BrowserService,
  sessionId: string,
  step: ComputerBrowserStep,
  validatedUrl: string,
  tabId?: string,
): Promise<string> {
  if (step.action === "navigate") {
    const res = await browser.agentNavigate(sessionId, validatedUrl, tabId);
    return JSON.stringify({
      action: step.action,
      url: res.url ?? validatedUrl,
      status: res.status ?? null,
    });
  }
  if (step.action === "snapshot") {
    const snap = await browser.agentCommand({ name: "browser.snapshot", sessionId, tabId });
    return `${snap.title} - ${snap.url}\n${snap.snapshot}`;
  }
  if (step.action === "screenshot") {
    const shot = await browser.agentCommand({ name: "browser.screenshot", sessionId, tabId });
    return JSON.stringify({ action: step.action, bytes: shot.data?.length ?? 0 });
  }
  if (step.action === "click") {
    if (!step.ref) {
      throw badRequest("computer_browser_step click requires ref", "missing_browser_ref");
    }
    await browser.agentCommand({ name: "browser.click", sessionId, ref: step.ref, tabId });
    return `Clicked ${step.ref}`;
  }
  if (step.action === "type") {
    await browser.agentCommand({
      name: "browser.type",
      sessionId,
      ref: step.ref,
      text: step.text ?? "",
      submit: step.submitsForm,
      tabId,
    });
    return "Typed text";
  }
  if (step.action === "press") {
    await browser.agentCommand({
      name: "browser.press",
      sessionId,
      key: step.key ?? "Enter",
      tabId,
    });
    return `Pressed ${step.key ?? "Enter"}`;
  }
  if (step.action === "accept_dialog") {
    const dialogId = typeof step.args?.dialogId === "string" ? step.args.dialogId : "";
    if (!dialogId) {
      throw badRequest(
        "computer_browser_step accept_dialog requires args.dialogId",
        "missing_dialog_id",
      );
    }
    await browser.agentCommand({ name: "browser.dialog", sessionId, dialogId, accept: true });
    return "Accepted dialog";
  }
  if (step.action === "evaluate") {
    const expression =
      typeof step.args?.expression === "string" ? step.args.expression : (step.text ?? "null");
    const evalRes = await browser.agentCommand({
      name: "browser.evaluate",
      sessionId,
      expression,
      tabId,
    });
    return JSON.stringify(evalRes);
  }
  throw badRequest(
    `Unsupported computer_browser_step action: ${step.action}`,
    "unsupported_browser_action",
  );
}

/** The built-in image engines, reading Gemini and OpenAI keys from the OS keychain. */
function defaultImageEngines(secrets: SecretStore): ImageEngineRegistry {
  const key = (name: "gemini.apiKey" | "openai.apiKey") => async () =>
    (await secrets.get(name)) ?? undefined;
  return createImageEngineRegistry({
    gemini: { apiKey: key("gemini.apiKey") },
    openai: { apiKey: key("openai.apiKey") },
  });
}

/** npm self-update for `codeden`, or the desktop app's own updater when it hosts the server. */
function createUpdates(opts: ServicesOptions, flags: Readonly<AfdeskFlags>): Updates {
  const selfUpdateEnabled = isAfdeskFeatureEnabled(flags, "selfUpdate");
  const common = {
    mode: () => opts.settings.get().updates.mode,
    enabled: selfUpdateEnabled,
    checksDisabled: process.env.CODEDEN_UPDATE_CHECK === "0" || !selfUpdateEnabled,
    notes: notesSources(),
    fetch: opts.updates?.fetch,
    intervalMs: opts.updates?.intervalMs,
    log: opts.log,
  };
  const desktop = opts.selfUpdate?.desktop;
  if (desktop) return new DesktopUpdateService({ ...common, desktop });
  return new UpdateService({
    ...common,
    home: opts.paths.home,
    host: opts.selfUpdate,
    registry: updateRegistry(),
  });
}
