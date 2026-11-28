import { rmSync } from "node:fs";
import { join } from "node:path";
import {
  CODEDEN_VERSION,
  type HostMode,
  type HostResumeResponse,
  type ServerLock,
} from "@codeden/contracts";
import { ImageEngineRegistry } from "@codeden/providers";
import { upgradeWebSocket } from "@hono/node-server";
import { readAfVersion } from "./af/host-posture";
import { projectionSnapshot } from "./af/projection-snapshot";
import { loadPublishCredential, type PublishCredentialHandle } from "./af/publish-credential";
import { presentAfDomainEvents } from "./af/realtime";
import { createAfInboxBridge } from "./af/server-inbox";
import { wireAfServer } from "./af/server-wiring";
import { type AfdeskFlags, isAfdeskFeatureEnabled, resolveAfdeskFlags } from "./afdesk-flags";
import {
  DESK_SERVER_LOCK_FILENAME,
  type LiveServerLockProof,
} from "./bots/backup/backup-constants-and-schemas";
import {
  acquireExclusiveServerLockHandle,
  registerLiveServerContextForDb,
  releaseOwnedServerLockSync,
  unregisterLiveServerContextForDb,
} from "./bots/backup/backup-path-guards";
import { readSafetyStateFromDb } from "./bots/backup/backup-sqlite-helpers";
import { BotBrowserManager } from "./bots/browser/manager";
import { createBotBrowserToolRegistry } from "./bots/browser/tools";
import { createPollerBackedEffectReadbackPort, MediaRecovery } from "./bots/content/media-recovery";
import { HTTP_MEDIA_TARGET_PREFIX, isHttpMediaEffect } from "./bots/content/media-slot-ledger";
import { BotStore } from "./bots/core/bot-store";
import { createBotPlatformWiring, recoverBotPlatformOnBoot } from "./bots/p45-wiring/adapters";
import { P45RunDriver } from "./bots/p45-wiring/run-driver";
import {
  createCompositeBotModelExecutor,
  createRunnerBotModelExecutorForBot,
} from "./bots/runtime/bot-live-run";
import { createHttpTextBotModelExecutor } from "./bots/runtime/http-text-executor";
import { publishOneShotDelta } from "./bots/runtime/one-shot-delta-bus";
import { ConnectorStore } from "./channels/connector-store";
import { ConnectorSupervisor } from "./channels/connector-supervisor";
import { ChannelInboundRouter } from "./channels/inbound-router";
import { ChannelPairingStore } from "./channels/pairing-store";
import { ConnectorRuntimeGate } from "./channels/runtime-gate";
import { ConnectorOAuthFlowManager } from "./connectors/oauth-flow";
import { openDatabase } from "./db/client";
import { projects as projectsTable, sessions as sessionsTable } from "./db/schema";
import { EventStore } from "./events/store";
import { DockerBackend } from "./execution/docker/backend";
import { SandboxService } from "./execution/sandboxes";
import {
  createDefaultResumeHelper,
  readBootEstopFlag,
  resolveStartupHostMode,
  runPostListenStartup,
  runPreListenStartup,
  type StartupHostModeResolution,
} from "./host";
import { writeJsonFile } from "./json-file";
import { createMcpHandler } from "./mcp/endpoint";
import type { McpExtensionMethodHandler } from "./mcp/registry";
import { getRequestMobileSession } from "./network/ingress";
import { resolveSshAttachPort } from "./network/ssh-attach";
import { ensureHome } from "./paths";
import { readPushConfig } from "./push/push-config";
import { createPushSenders, PushDispatcher } from "./push/push-dispatcher";
import { PushTokenStore } from "./push/push-store";
import {
  createAppQaCliExecutor,
  loadQaSuiteCatalog,
  QaArtifactStore,
  QaNodeLeaseManager,
  QaP0LocalRunner,
  QaService,
} from "./qa";
import { createBotRealtimeBroadcaster } from "./realtime/bot-events";
import { mountBrowserSockets } from "./realtime/browser-routes";
import { WsHub } from "./realtime/hub";
import { mountTerminalSocket } from "./realtime/terminal-routes";
import { TerminalBridge } from "./realtime/terminals";
import { agUiRoutes } from "./routes/ag-ui";
import { createApi } from "./routes/api";
import { findWebDir, mountWeb } from "./routes/static";
import { RunnerHub } from "./runner/hub";
import { loopbackOrigins } from "./security";
import { createServerHttpHost, gitIdentity, startHomeRunner } from "./server-network";
import type { RunningServer, StartServerOptions } from "./server-types";
import { createServices } from "./services/container";
import { conflict, ServiceError } from "./services/errors";
import { runTool } from "./services/exec";
import { FILE_RESET_NOTICES, reportFileReset } from "./services/file-reset-notice";
import { afProjectView } from "./services/projects/af-projects";
import { runnerHasLiveAfWorker } from "./services/runner-port";
import { SearchBackfill } from "./services/search/backfill";
import { createSecretStore, MemorySecretStore } from "./services/secrets";
import { sessionWorkdir } from "./services/sessions/workdir";
import { SettingsStore } from "./settings-store";
import { generateToken } from "./token";

export { createLiveAfLegacyGuard } from "./af/live-legacy-guard";
export type { RunningServer, StartServerOptions } from "./server-types";

export interface DeskServerLockHandle {
  readonly lockPath: string;
  readonly proof: LiveServerLockProof;
  release: () => Promise<void>;
}

export async function acquireDeskServerLock(homeDir: string): Promise<DeskServerLockHandle> {
  const lockPath = join(homeDir, DESK_SERVER_LOCK_FILENAME);
  const acquired = await acquireExclusiveServerLockHandle(lockPath);
  let released = false;
  const onProcessExit = () => {
    if (released) return;
    released = true;
    releaseOwnedServerLockSync(acquired.lockPath);
  };
  process.once("exit", onProcessExit);
  return {
    lockPath: acquired.lockPath,
    proof: acquired.proof,
    release: async () => {
      if (released) return;
      released = true;
      process.off("exit", onProcessExit);
      await acquired.release();
    },
  };
}

/**
 * Start the CodeDen server (§4.1). This is the only entry point; it imports nothing
 * platform-specific so a desktop shell can host it later (§17).
 */
export async function startServer(opts: StartServerOptions): Promise<RunningServer> {
  const flags = resolveAfdeskFlags(opts.afdeskFlags);
  const hostResolution = resolveStartupHostMode({
    headlessHost: isAfdeskFeatureEnabled(flags, "headlessHost"),
    modeFile: opts.host?.modeFile,
  });
  const paths = ensureHome(opts.dataDir);
  const staticForbiddenRoots = [
    paths.home,
    paths.worktrees,
    ...(opts.projectsDir ? [opts.projectsDir] : []),
    ...(opts.publishCredential?.forbiddenRoots ?? []),
  ];
  const publishCredential = loadPublishCredential({
    ...opts.publishCredential,
    forbiddenRoots: staticForbiddenRoots,
  });
  const deskLock = await acquireDeskServerLock(paths.home);
  let openDb: ReturnType<typeof openDatabase> | undefined;
  let startupCleanup: (() => Promise<void>) | undefined;
  try {
    return await startServerWithLock(
      opts,
      flags,
      hostResolution,
      paths,
      deskLock,
      publishCredential,
      (db) => {
        openDb = db;
      },
      (fn) => {
        startupCleanup = fn;
      },
    );
  } catch (error) {
    if (startupCleanup) {
      await startupCleanup().catch(() => undefined);
    } else {
      try {
        openDb?.close();
      } catch (closeErr) {
        console.error("Failed to close database during startup failure cleanup", closeErr);
      }
      await deskLock.release();
    }
    throw error;
  }
}

async function startServerWithLock(
  opts: StartServerOptions,
  flags: Readonly<AfdeskFlags>,
  hostResolution: StartupHostModeResolution,
  paths: ReturnType<typeof ensureHome>,
  deskLock: DeskServerLockHandle,
  publishCredential: PublishCredentialHandle | undefined,
  onDatabaseOpened: (db: ReturnType<typeof openDatabase>) => void,
  onCleanupReady: (cleanup: () => Promise<void>) => void,
): Promise<RunningServer> {
  const rawLog = opts.log ?? (() => {});
  const log = publishCredential
    ? (message: string) => rawLog(publishCredential.redact(message))
    : rawLog;
  const instanceId = opts.host?.instanceId ?? generateToken(16);
  let currentHostMode: HostMode = hostResolution.mode;
  const bootHold = hostResolution.mode === "boot-hold";
  const database = openDatabase(paths.db, opts.migrationsDir);
  onDatabaseOpened(database);
  if (publishCredential) {
    const dbProjectPaths = database.db
      .select({ path: projectsTable.path })
      .from(projectsTable)
      .all()
      .map((row) => row.path);
    const dbWorktreePaths = database.db
      .select({ worktreePath: sessionsTable.worktreePath })
      .from(sessionsTable)
      .all()
      .flatMap((row) => (row.worktreePath ? [row.worktreePath] : []));
    publishCredential.assertPathAllowed([...dbProjectPaths, ...dbWorktreePaths]);
  }
  registerLiveServerContextForDb(database.client, {
    proof: deskLock.proof,
    readSafetyState: () => readSafetyStateFromDb(database.client),
  });
  const store = new EventStore(database.db);
  const settings = new SettingsStore(paths.settings);
  if (settings.reset) reportFileReset(settings.reset, FILE_RESET_NOTICES.settings, { store, log });
  const startedAt = Date.now();
  let port = opts.port;
  let closing: Promise<void> | undefined;

  // Runners call back into the terminal and browser bridges and session recovery, which exist
  // once the services and routes below are made; nothing connects before `add` at the end.
  const runners = new RunnerHub({
    db: database.db,
    store,
    mcpUpstreamUrl: () => `http://127.0.0.1:${port}/mcp`,
    // Sandboxed runners reach the same MCP handler over their link (`/mcp` stays loopback).
    mcpLink: (request, mcpOpts) => mcp(request, mcpOpts),
    onStatus: () => hub.broadcastRunner(runners.status()),
    onStream: (stream) => {
      if (stream.kind === "pty.output") terminals.onStream(stream);
      else if (stream.kind === "oneShot.delta") {
        publishOneShotDelta(stream.oneShotRequestId, stream.text);
      } else browserBridge.onStream(stream);
    },
    onHomeProcessEvent: (event, ts) => {
      services.afRuntime?.attachLoop.handleProcessEvent(event, Date.parse(ts));
    },
    onReady: (runnerId) => {
      if (bootHold) return;
      services.checksLoop.onRunnerReady();
      void services.recovery.onRunnerReady(runnerId);
    },
    requestTimeoutFloorMs: opts.runnerRequestTimeoutFloorMs,
    log,
  });
  const runnerStatus = () => runners.status();
  let afInbox!: ReturnType<typeof createAfInboxBridge>;
  const hub = new WsHub(store, database.db, runnerStatus, {
    flushMs: opts.realtimeFlushMs,
    updateStatus: () => services.updates.snapshot(),
    inboxSnapshot: () => afInbox.snapshot(),
    onInboxSnapshotError: (error) => {
      services.prObserver.queueInboxChange(afInbox.publish);
      log(`WS inbox snapshot failed: ${String(error)}`);
    },
    artifacts: { artifactForPath: (path) => services.artifacts.artifactForPath(path) },
    presentDomainEvents: (events) =>
      presentAfDomainEvents(
        events,
        af.projectionStatus() === "ready" ? projectionDb : null,
        services,
      ),
  });
  const botBroadcaster = createBotRealtimeBroadcaster({ hub, store });
  const secrets =
    opts.secrets === "memory"
      ? new MemorySecretStore()
      : (opts.secrets ?? (await createSecretStore(log)));
  const builtin = opts.builtinProviders ?? process.env.CODEDEN_BUILTIN_PROVIDERS !== "0";
  const exec = opts.exec ?? runTool;
  const sandboxes = new SandboxService({
    db: database.db,
    hub: runners,
    docker: isAfdeskFeatureEnabled(flags, "dockerBackend")
      ? (opts.executionBackends?.docker ??
        new DockerBackend({ home: paths.home, exec, gitIdentity: () => gitIdentity(exec), log }))
      : undefined,
    enabled: isAfdeskFeatureEnabled(flags, "dockerBackend"),
    // Sandboxes run only providers that need no credentials yet: Fake, when the server has it.
    fake: opts.enableFakeProvider === true,
    connectTimeoutMs: opts.sandboxConnectTimeoutMs,
    log,
  });

  const af = wireAfServer({ ...opts, publishCredential }, paths.home, {
    log,
    detectRegisteredProjectGit: (path) => services.projects.detectRegisteredProjectGit(path),
    projectView: (projection) =>
      afProjectView(
        services.projects.list({ includeArchived: true }),
        projection,
        database.db,
        store,
      ),
    onProjectionUpdated: () => {
      if (!bootHold) {
        void services.afRuntime?.conflictTracker.refresh();
        if (projectionDb?.isInitialized()) {
          const snap = projectionSnapshot(projectionDb, log);
          if (snap) services.orchestration.onProjectionSnapshot(snap);
        }
      }
      hub.broadcastResync("projection_updated");
    },
    onInboxReady: () => {
      try {
        afInbox?.publish();
      } catch (error) {
        services.prObserver.queueInboxChange(() => afInbox?.publish());
        log(`Initial AF inbox publication failed: ${String(error)}`);
      }
    },
    workerIsActive: (session) => runnerHasLiveAfWorker(runners.forSession(session.id), session.id),
    getAttachLoop: () => services.afRuntime?.attachLoop,
    getProgressLoop: () => services.afRuntime?.progressLoop,
  });
  const { afInvoker, projectionDb, projector, afGuard } = af;
  if (publishCredential && projectionDb) {
    try {
      const projectedProjects = projectionDb.getProjects().map((entry) => entry.path);
      const projectedWorktrees = projectionDb
        .getRuns()
        .flatMap((entry) => (entry.row.worktree ? [entry.row.worktree] : []));
      publishCredential.assertPathAllowed([...projectedProjects, ...projectedWorktrees]);
    } catch (error) {
      af.stop();
      af.close();
      throw error;
    }
  }

  let mcpExtensionDispatcher: McpExtensionMethodHandler | undefined;
  const services = createServices({
    db: database.db,
    botDb: database.client,
    botBroadcaster,
    mcpExtensionDispatcher: (method, params, caller) =>
      mcpExtensionDispatcher
        ? mcpExtensionDispatcher(method, params, caller)
        : Promise.resolve(undefined),
    store,
    settings,
    paths,
    runner: runners.home(),
    runners,
    sandboxes,
    secrets,
    exec: opts.exec,
    locate: opts.locate,
    refreshPath: opts.refreshPath,
    utility: opts.utility,
    userHome: opts.userHome,
    projectsDir: opts.projectsDir,
    askUserWaitMs: opts.askUserWaitMs,
    imageEngines: opts.imageEngines ?? (builtin ? undefined : new ImageEngineRegistry([])),
    voice: opts.voice,
    localStt: opts.localStt,
    orchestration: opts.orchestration,
    github: opts.github,
    automations: opts.automations,
    factory: opts.factory,
    selfUpdate: opts.selfUpdate,
    updates: opts.updates,
    worktreeCleanup: opts.worktreeCleanup,
    autoRetry: opts.autoRetry,
    gitBroker: opts.gitBroker,
    afdeskFlags: opts.afdeskFlags,
    powerStateProvider: opts.powerStateProvider,
    afLegacyGuard: afGuard,
    allowFakeAfScope: opts.enableFakeProvider === true,
    projectionDb: projectionDb ?? undefined,
    afInvoker,
    prObserver: opts.prObserver,
    refreshBoard: projector ? (signal) => projector.refresh(undefined, signal) : undefined,
    afRuntime:
      opts.runner !== false && projectionDb
        ? {
            db: projectionDb,
            invoker: af.attachInvoker,
            getHostId: af.hostId,
            isProjectionReady: () => af.projectionStatus() === "ready",
            onBackoffChanged: () => hub.broadcastResync("projection_updated"),
          }
        : undefined,
    log,
  });
  const botPlatform = createBotPlatformWiring({
    db: database.client,
    homeDir: paths.home,
    runners,
    settings: () => services.settings.get(),
    secrets,
    afInvoker,
    extensionsDir: opts.extensionsDir,
    classBEnabled: opts.classBEnabled,
    onExtensionLog: (record) => log(`ext: ${JSON.stringify(record)}`),
    getLimitedProviders: () => {
      const out: Record<string, string> = {};
      for (const w of services.usage.rateLimitWindows()) {
        if (
          !w.stale &&
          (w.status === "limited" || (w.usedPercent !== null && w.usedPercent >= 100)) &&
          w.resetsAt
        ) {
          out[w.provider] = w.resetsAt;
        }
      }
      return out;
    },
    getReadyProviders: () => services.runner.providers().map((p) => p.id),
    resolveRepoPath: (repoId) => {
      const matched = services.projects
        .list({ includeArchived: false })
        .find((project) => project.id === repoId);
      if (!matched?.path) {
        throw new Error(`Unknown active registered project for repoId "${repoId}"`);
      }
      return matched.path;
    },
    resolveExistingRepoPath: (repoId) => {
      const matched = services.projects
        .list({ includeArchived: true })
        .find((project) => project.id === repoId);
      if (!matched?.path) {
        throw new Error(`Unknown registered project for repoId "${repoId}"`);
      }
      return matched.path;
    },
  });
  const httpTextBotStore = new BotStore(database.client, { skipSchemaInit: true });
  const httpTextExecutor = createHttpTextBotModelExecutor({
    secrets,
    settings: () => services.settings.get(),
    getBinding: (bindingId) => httpTextBotStore.getProviderBinding(bindingId),
  });
  const botBrowserManager = new BotBrowserManager({
    homeDir: paths.home,
    db: database.client,
    broadcaster: botBroadcaster,
    reservedPorts: () => (port > 0 ? [port] : []),
    log,
  });
  const botRunDriver = new P45RunDriver({
    db: database.client,
    botBrowserManager,
    botsRoot: join(paths.home, "bots"),
    skillTreeFs: botPlatform.ports.skillTreeFs,
    grants: botPlatform.ports.toolGrants,
    jail: botPlatform.jail,
    workflowRunner: botPlatform.workflowRunner,
    resolveWorkflowDefinition: botPlatform.resolveWorkflowDefinition,
    onHandoffDispatched: (event) => {
      botPlatform.handoffConsumer.onHandoffDispatched(event);
    },
    approvals: botPlatform.ports.approvals,
    policy: botPlatform.ports.policy,
    secrets: botPlatform.ports.secrets,
    estop: botPlatform.ports.estop,
    vault: botPlatform.ports.vault,
    mcpTasksRuntime: botPlatform.mcpTasksRuntime,
    isShimAvailable: (shimId) => botPlatform.extensionHost.isShimLoaded(shimId),
    subscriptions: botPlatform.subscriptions,
    triggerPipeline: botPlatform.triggerPipeline,
    modelExecutor: (botId) =>
      createCompositeBotModelExecutor({
        runnerExecutor: createRunnerBotModelExecutorForBot({
          db: database.client,
          runners,
          botId,
          options: {
            mcpTokens: services.mcpTokens,
            settings: () => services.settings.get(),
            quotaFailover: services.quotaFailover,
            resolveAccountEnv: (accountId) =>
              services.providerAccounts.resolveAccountEnvForExecution(accountId),
          },
        }),
        httpTextExecutor,
      }),
    broadcaster: botBroadcaster,
    delegationManager: botPlatform.delegationManager ?? undefined,
    mediaSlotLedger: botPlatform.mediaSlotLedger,
    mediaJobPoller: botPlatform.mediaJobPoller,
    media: {
      secrets,
      settings: () => services.settings.get(),
      registry: botPlatform.mediaRegistry,
      ledger: botPlatform.mediaSlotLedger,
    },
    flushShimTelemetry: () => botPlatform.extensionHost.flushShimTelemetry(database.client),
    onRunQueued: (runId) => {
      botRunDriver.advanceQueuedRunToPrecheck(runId);
    },
  });
  let stopUpdateEvents: () => void = () => {};
  const { afStarted } = await runPreListenStartup(
    hostResolution.mode,
    {
      extensionHostInit: async () => {
        await botPlatform.extensionHost.init();
        services.extensionHost = botPlatform.extensionHost;
        mcpExtensionDispatcher = botPlatform.mcpExtensionDispatcher;
      },
      readBootEstop: () => readBootEstopFlag(database.client),
      recoverBotPlatformOnBoot: () =>
        recoverBotPlatformOnBoot({
          db: database.client,
          homeDir: paths.home,
          arbiter: botPlatform.arbiter,
          takeover: botPlatform.takeover,
          extensionHost: botPlatform.extensionHost,
          mcpTasksRuntime: botPlatform.mcpTasksRuntime,
          mediaSlotLedger: botPlatform.mediaSlotLedger,
          nativeSkillServerIds: botPlatform.nativeSkillServerIds,
        }),
      markEstopMediaEffects: () => {
        if (!botPlatform.mediaSlotLedger) return;
        try {
          const nowMs = Date.now();
          const activeHttpMedia = botPlatform.mediaSlotLedger
            .listByStates(["reserved", "submitted"])
            .filter(isHttpMediaEffect);
          for (const effect of activeHttpMedia) {
            botPlatform.mediaSlotLedger.markUncertain(effect.effectId, { nowMs });
          }
        } catch (err) {
          log(`media boot estop quarantine failed: ${err instanceof Error ? err.name : "error"}`);
        }
      },
      reconcileInFlightMediaEffects: async () => {
        if (!botPlatform.mediaJobPoller) return;
        try {
          const readbackPort = createPollerBackedEffectReadbackPort(botPlatform.mediaJobPoller, {
            ledger: botPlatform.mediaSlotLedger,
          });
          await new MediaRecovery(botPlatform.mediaSlotLedger).reconcileInFlightEffects({
            targetChannelPrefix: HTTP_MEDIA_TARGET_PREFIX,
            skipUncertainReadback: true,
            readbackPort,
          });
        } catch (err) {
          log(`media boot recovery failed: ${err instanceof Error ? err.name : "error"}`);
        }
      },
      reconcileUncertainMediaRuns: () => {
        botRunDriver.reconcileUncertainMediaRuns();
      },
      wireBotTriggerQueueDrain: () => {
        botPlatform.setTriggerRunQueuedHandler(() => {
          if (!botRunDriver.isRunning()) return;
          void botRunDriver.drainOnce();
        });
      },
      afStart: () => af.start(),
      imagesRefresh: () => {
        void services.images.refresh();
      },
      lifecycleStart: () => {
        services.lifecycle.start();
      },
      orchestrationStart: () => {
        services.orchestration.start();
      },
      githubStart: () => {
        services.github.start({
          sync: opts.github?.sync ?? process.env.CODEDEN_GITHUB_SYNC !== "0",
        });
      },
      redetectorStart: () => {
        services.redetector.start();
      },
      usageStart: () => {
        services.usage.start();
      },
      afInboxBridge: ({ observePr }) => {
        afInbox = createAfInboxBridge({
          services,
          broadcastInbox: (snapshot, unchanged) => hub.broadcastInbox(snapshot, unchanged),
          observePr,
          log,
          inboxState: af.inboxState,
          isInboxReady: af.isInboxReady,
        });
      },
      automationsStart: () => {
        services.automations.start();
      },
      factoryStart: () => {
        services.factory.start();
      },
      worktreeCleanupStart: () => {
        services.worktreeCleanup.start();
      },
      unwatchedApprovalsStart: () => {
        services.unwatchedApprovals.start();
      },
      generatedImagesStart: () => {
        void services.generatedImages.start();
      },
      prFeedbackStart: () => {
        services.prFeedback.start();
      },
      autoRetryStart: () => {
        services.autoRetry.start();
      },
      checksLoopStart: () => {
        services.checksLoop.start();
      },
      inboxSettlerStart: () => {
        services.inboxSettler.start();
      },
      botRunDriverStart: () => {
        botRunDriver.start();
      },
      subscribeUpdateEvents: () => {
        stopUpdateEvents = services.updates.onChange((status) => hub.broadcastUpdate(status));
      },
      updatesStart: () => {
        services.updates.start();
      },
    },
    {
      automationsEnabled: isAfdeskFeatureEnabled(flags, "automations"),
      factoryEnabled: isAfdeskFeatureEnabled(services.flags, "factory"),
      selfUpdateEnabled: isAfdeskFeatureEnabled(flags, "selfUpdate"),
      observePrInNormal: Boolean(
        services.afRuntime || opts.prObserver || opts.afInvoker || opts.invoker,
      ),
      hasMediaJobPoller: Boolean(botPlatform.mediaJobPoller),
    },
  );

  let baseOrigins = new Set<string>();
  const {
    app,
    wss,
    httpServer,
    listener,
    network,
    tailscale,
    sshAttach,
    sessionCookie,
    tokenCookie,
  } = createServerHttpHost({
    serverOpts: opts,
    flags,
    paths,
    store,
    instanceId,
    log,
    getPort: () => port,
    getBaseOrigins: () => baseOrigins,
    getHostId: af.hostId,
    onCloseSessionWs: (sessionId) => hub.closeSession(sessionId),
    onCloseAllMobileWs: () => hub.closeMobileSessions(),
  });
  const pushStore = new PushTokenStore(database.client);
  const pushSenders = createPushSenders(readPushConfig());
  const push = new PushDispatcher({
    db: database.client,
    store: pushStore,
    senders: pushSenders,
    liveDeviceIds: () =>
      new Set(
        network.store
          .liveSessions()
          .filter(
            (session) => session.scope === "mobile:standard" || session.scope === "mobile:readonly",
          )
          .map((session) => session.id),
      ),
    log,
  });
  const detachPush = pushSenders.length > 0 ? push.attach(botBroadcaster) : () => {};
  const detachQaPush = pushSenders.length > 0 ? push.attachEventStore(store) : () => {};
  const qaArtifactRoot =
    process.env.AFDESK_QA_ARTIFACT_ROOT?.trim() || join(paths.home, "qa-evidence");
  const qaArtifactStore = new QaArtifactStore({
    db: database.db,
    artifactRootDir: qaArtifactRoot,
  });
  const qaAppQaBin = process.env.AFDESK_APP_QA_BIN?.trim();
  const qaExecutor =
    opts.qa?.executor ??
    (qaAppQaBin ? createAppQaCliExecutor({ appQaBin: qaAppQaBin }) : undefined);
  const qaCatalog = opts.qa?.catalog ?? loadQaSuiteCatalog(join(paths.home, "qa-suites.json"));
  let qaRunner: QaP0LocalRunner | undefined;
  const qaService = new QaService({
    db: database.db,
    artifactStore: qaArtifactStore,
    getProjectionDb: () => (af.projectionStatus() === "ready" ? projectionDb : null),
    catalog: qaCatalog,
    eventStore: store,
    dispatchEnabled: bootHold ? false : (opts.qa?.dispatchEnabled ?? true),
    onDispatchRequested: (target) => {
      qaRunner?.enqueue(target);
    },
    onCancelRunning: (target) => {
      void qaRunner?.cancelRunning(target);
    },
  });
  qaRunner = new QaP0LocalRunner({
    service: qaService,
    artifactStore: qaArtifactStore,
    journalDir: join(paths.home, "qa-journal"),
    executor: qaExecutor,
    appQaSha: opts.qa?.appQaSha,
    log,
  });
  const qaNodeLease = new QaNodeLeaseManager({
    db: database.db,
    qaService,
    artifactStore: qaArtifactStore,
    leaseTtlMs: opts.qa?.leaseTtlMs,
  });
  const shutdownServer = ({ stopRunner }: { stopRunner: boolean }) => {
    opts.onShutdownStart?.();
    const timeoutMs = opts.shutdownTimeoutMs ?? 15_000;
    setTimeout(() => {
      let settled = false;
      let deadline: ReturnType<typeof setTimeout> | undefined;
      const finish = (exitCode: number) => {
        if (settled) return;
        settled = true;
        if (deadline) clearTimeout(deadline);
        opts.onShutdownRequest?.(exitCode);
      };
      if (Number.isFinite(timeoutMs) && timeoutMs > 0) {
        deadline = setTimeout(() => {
          log(`server shutdown timed out after ${timeoutMs}ms; forcing exit`);
          if ("closeAllConnections" in httpServer) httpServer.closeAllConnections();
          finish(1);
        }, timeoutMs);
        deadline.unref();
      }
      void close({ stopRunner })
        .then(
          () => 0,
          (error: unknown) => {
            log(`server shutdown failed: ${String(error)}`);
            return 1;
          },
        )
        .then((exitCode) => finish(exitCode));
    }, 50);
  };
  let resumingHost = false;
  const hostResumeHelper =
    opts.host?.resumeHelper ?? createDefaultResumeHelper({ hostctlBin: opts.host?.hostctlBin });
  const hostResume = async (): Promise<HostResumeResponse> => {
    if (currentHostMode !== "boot-hold" || resumingHost) {
      throw conflict(`Host cannot resume from mode "${currentHostMode}"`, "host_resume_forbidden");
    }
    resumingHost = true;
    try {
      await hostResumeHelper();
    } catch (error) {
      resumingHost = false;
      throw new ServiceError(
        502,
        "host_resume_failed",
        `Failed to invoke host resume helper: ${error instanceof Error ? error.message : String(error)}`,
        { cause: error },
      );
    }
    currentHostMode = "normal";
    store.append([
      {
        type: "host.mode_changed",
        sessionId: null,
        payload: { mode: "normal", instanceId },
      },
    ]);
    shutdownServer({ stopRunner: false });
    return { ok: true, mode: "normal", restarting: true };
  };
  const channelPairingStore =
    opts.channelPairingStore ??
    new ChannelPairingStore({ filePath: join(paths.home, "channel-pairings.json") });
  const connectorRuntimeGate = new ConnectorRuntimeGate({ db: database.client });
  const connectorStore = new ConnectorStore(database.client);
  const channelInboundRouter = new ChannelInboundRouter({
    runtimeGate: connectorRuntimeGate,
    pairingStore: channelPairingStore,
    connectorStore,
    gateway: opts.channelGateway,
    triggerPipeline: botPlatform.triggerPipeline,
  });
  const connectorSupervisor = new ConnectorSupervisor({
    store: connectorStore,
    vault: botPlatform.connectorVault,
    runtimeGate: connectorRuntimeGate,
    inboundRouter: channelInboundRouter,
    log,
  });
  const connectorOAuthManager = new ConnectorOAuthFlowManager();
  await qaRunner.reconcileOnStartup();
  const api = createApi({
    services,
    pushStore,
    push,
    qaService,
    qaArtifactStore,
    qaNodeLease,
    hostMode: () => currentHostMode,
    headlessHost: hostResolution.headlessHost,
    instanceId,
    hostResume,
    botDb: database.client,
    botRunDriver,
    botBrowserManager,
    botPlatform,
    botRealtimeHub: hub,
    botBroadcaster,
    runnerStatus,
    inboxSnapshot: afInbox.httpSnapshot,
    afInboxCount: afInbox.httpCount,
    isInboxReady: af.isInboxReady,
    startedAt,
    network: { network, tailscale, sshAttach, sessionCookie, tokenCookie, token: opts.token },
    channelPairingStore,
    channelGateway: opts.channelGateway,
    deliverChannelPairingCode: opts.deliverChannelPairingCode,
    webhookIngress: opts.webhookIngress,
    connectorStore,
    connectorVault: botPlatform.connectorVault,
    connectorSupervisor,
    connectorRuntimeGate,
    connectorOAuthManager,
    serverPort: () => port,
    log,
    shutdown: shutdownServer,
    afGuard,
    projectionDb: projectionDb ?? undefined,
    inboxState: af.inboxState,
    afInvoker,
    hostId: af.hostId,
    getMachineStateRoot: af.getMachineStateRoot,
    projectionStatus: af.projectionStatus,
    diagnostics: af.diagnostics,
    refreshProjectDisplay: af.refreshProjectDisplay,
    prepareProjectGit: af.prepareProjectGit,
    refreshProjection: projector ? () => projector.refresh() : undefined,
    getContainment: af.getContainment,
    getDoctorScope: af.getDoctorScope,
    onAfterOp: (op) => {
      if (
        op === "project-add" ||
        op === "project-remove" ||
        op === "hold-global" ||
        op === "install"
      ) {
        af.invalidateDoctorScope();
      }
      if (op === "project-add" || op === "project-remove" || op === "install") {
        return projector?.refresh();
      }
      void projector?.refresh();
    },
    testMode: af.testMode,
  });
  app.get("/.well-known/afdesk/environment", async (c) => {
    const afVersion = await readAfVersion(af.getMachineStateRoot);
    return c.json({
      ...(await tailscale.environmentInfo()),
      ...(afVersion !== undefined ? { afVersion } : {}),
    });
  });
  app.route("/api/ag-ui", agUiRoutes({ db: database.client, broadcaster: botBroadcaster }));
  app.route("/api", api);
  const botBrowserRegistry = createBotBrowserToolRegistry(
    {
      manager: botBrowserManager,
      db: database.client,
      broadcaster: botBroadcaster,
    },
    services,
    log,
  );
  const mcp = createMcpHandler({
    tokens: services.mcpTokens,
    registry: services.tools,
    botRegistry: botBrowserRegistry,
    extensionHost: botPlatform.extensionHost,
    log,
  });
  app.all("/mcp", (c) => mcp(c.req.raw));
  app.get(
    "/ws",
    upgradeWebSocket((c) => hub.handlers({ sessionId: getRequestMobileSession(c?.req?.raw)?.id })),
  );
  const terminals = new TerminalBridge({
    runner: services.runner,
    runners,
    cwdFor: (sessionId) => {
      const session = sessionId ? services.sessionRepo.find(sessionId)?.session : undefined;
      return session ? sessionWorkdir(session) : paths.home;
    },
    legacyGuard: afGuard,
    log,
  });
  const stopTerminalEvents = store.subscribe((events) => terminals.onEvents(events));
  mountTerminalSocket(app, terminals, services, afGuard);
  const browserBridge = mountBrowserSockets(app, services, log);
  mountWeb(app, findWebDir(opts.webDir));

  let searchBackfill: SearchBackfill | undefined;
  let url = "";
  let runner: Awaited<ReturnType<typeof startHomeRunner>>;
  onCleanupReady(() => close({ stopRunner: false }));

  if (network.store.enabled && !network.store.passwordSet) {
    log("network access is on but no password is set: listening on 127.0.0.1 only");
  }
  await runPostListenStartup(
    hostResolution.mode,
    {
      qaStartup: async () => {
        qaArtifactStore.cleanupOrphans();
        await qaRunner.reconcileOnStartup();
        qaNodeLease.start();
      },
      afPrepareHost: () => af.prepareHost(),
      tailscaleRecoverPendingCleanup: async () => {
        await tailscale.recoverPendingCleanup();
        if (hostResolution.headlessHost) {
          await tailscale.restoreDesiredServe();
        }
      },
      httpListen: async () => {
        port = await listener.listen(opts.port, network.desiredHost());
        baseOrigins = new Set([...loopbackOrigins(port), ...(opts.allowedOrigins ?? [])]);
        url = `http://127.0.0.1:${port}`;
        if (hostResolution.headlessHost) {
          await sshAttach.listen(resolveSshAttachPort(opts));
        }
        const deskMcpToken = services.mcpTokens.mint({
          role: "agent",
          projectId: null,
          sessionId: "desk_mcp_loopback",
        });
        botPlatform.registerMcpEndpoint("desk", {
          url: `${url}/mcp`,
          headers: { authorization: `Bearer ${deskMcpToken}` },
          protocolVersion: "2026-07-28",
          capabilities: {
            protocolVersion: "2026-07-28",
            resources: {},
            tools: { listChanged: false },
            tasks: { list: {}, cancel: {} },
          },
        });
      },
      writeServerLock: () => {
        const lock: ServerLock = {
          pid: process.pid,
          port,
          version: CODEDEN_VERSION,
          startedAt: new Date(startedAt).toISOString(),
        };
        writeJsonFile(paths.serverLock, lock, 0o600);
        log(`server listening on ${url}`);
        if (network.enabled) {
          log(
            `network access on: ${network
              .addresses()
              .map((a) => `${a.label} ${a.url}`)
              .join(", ")}`,
          );
        }
      },
      discoverBotMcpEndpoints: () => {
        void botPlatform
          .discoverBotConnectionMcpEndpoints({ log })
          .catch((error: unknown) => log(`mcp connector discovery failed: ${String(error)}`));
      },
      searchBackfillStart: () => {
        searchBackfill = new SearchBackfill(database.db, { log });
        searchBackfill.start();
      },
      setupStatusRefresh: () => {
        services.setup
          .status({ refresh: true })
          .catch((error: unknown) => log(`setup: ${String(error)}`));
      },
      startHomeRunner: async () => {
        runner = await startHomeRunner({ serverOpts: opts, builtin, paths, runners, log });
      },
      afRuntimeStart: (started) => {
        void services.afRuntime?.start(started);
      },
      sandboxesReattach: () => {
        void sandboxes.reattach();
      },
    },
    {
      dockerBackendEnabled: isAfdeskFeatureEnabled(flags, "dockerBackend"),
      checkSetupOnStart: opts.checkSetupOnStart !== false,
    },
    afStarted,
  );
  void connectorSupervisor.start().catch((error: unknown) => {
    log(`connector supervisor start failed: ${String(error)}`);
  });

  async function close(closeOpts: { stopRunner?: boolean } = {}): Promise<void> {
    closing ??= (async () => {
      const afStopped = services.afRuntime?.stop();
      af.stop();
      services.lifecycle.stop();
      services.orchestration.stop();
      services.github.stop();
      // Its git checks run in project folders: waited for below, before the database closes.
      const redetectorStopped = services.redetector.stop();
      services.usage.stop();
      services.automations.stop();
      services.factory.stop();
      services.worktreeCleanup.stop();
      services.unwatchedApprovals.stop();
      services.generatedImages.stop();
      services.prFeedback.stop();
      services.autoRetry.stop();
      services.checksLoop.stop();
      services.inboxSettler.stop();
      connectorSupervisor.stop();
      connectorOAuthManager.dispose();
      botRunDriver.stop();
      botPlatform.subscriptions.abortAll("server_shutdown");
      await botBrowserManager.killAll("server_shutdown");
      try {
        botPlatform.extensionHost.flushShimTelemetry(database.client);
      } catch (flushErr) {
        log(`failed to flush shim telemetry on shutdown: ${String(flushErr)}`);
      }
      afInbox.stop();
      const prObserverStopped = services.prObserver.stop();
      services.updates.stop();
      await searchBackfill?.stop();
      await services.localStt.stop();
      await redetectorStopped;
      stopUpdateEvents();
      detachPush();
      detachQaPush();
      qaNodeLease.stop();
      qaRunner?.stop();
      stopTerminalEvents();
      await runners.close({ stopHome: closeOpts.stopRunner });
      await afStopped;
      hub.close();
      wss.close();
      await sshAttach.close();
      await tailscale.close();
      await listener.close();
      if ("closeAllConnections" in httpServer) httpServer.closeAllConnections();
      await prObserverStopped;
      if (!opts.projectionDb && services.projectionDb !== projectionDb) {
        services.projectionDb.close();
      }
      af.close();
      unregisterLiveServerContextForDb(database.client);
      database.close();
      rmSync(paths.serverLock, { force: true });
      await deskLock.release();
    })();
    return closing;
  }

  return {
    port,
    url,
    launchUrl: `${url}/?token=${opts.token}`,
    instanceId,
    get hostMode() {
      return currentHostMode;
    },
    paths,
    store,
    database,
    services,
    runner,
    runners,
    network,
    tailscale,
    sshAttach,
    get sshAttachPort() {
      return sshAttach.port;
    },
    projectionDb,
    afInvoker,
    afGuard,
    botPlatform,
    botRunDriver,
    extensionHost: botPlatform.extensionHost,
    projector,
    qaService,
    qaRunner,
    qaNodeLease,
    broadcastResync: (
      reason?: "gap" | "too_far_behind" | "server_restarted" | "projection_updated",
    ) => hub.broadcastResync(reason),
    getProjectionSnapshot: af.getProjectionSnapshot,
    close,
  };
}

/** Type of the HTTP API for the Hono RPC client (`hc<AppType>(baseUrl + "/api")`). */
export type AppType = ReturnType<typeof createApi>;
