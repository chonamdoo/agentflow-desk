import { existsSync } from "node:fs";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  type ActivitySummary,
  CODEDEN_VERSION,
  type HealthResponse,
  type HostMode,
  type HostResumeResponse,
  type ProviderSecretKey,
  type Session,
  SessionSnapshotQuery,
  type SettingsPatch,
  type Snapshot,
  summarizeActivity,
} from "@codeden/contracts";
import { inArray } from "drizzle-orm";
import { Hono } from "hono";
import { buildAfState } from "../af/af-state";
import type { createContainmentReader, DoctorScopeSnapshot } from "../af/containment";
import { AfDiagnosticsTracker } from "../af/diagnostics";
import { type AfInboxState, getMergedInboxCounts, listMergedInbox } from "../af/inbox";
import {
  FileIncidentTrackingStore,
  type IncidentTrackingStore,
} from "../af/incident-tracking-store";
import { af } from "../af/invoke";
import { type AfLegacyRouteGuard, DEFAULT_AF_LEGACY_GUARD } from "../af/legacy-guard";
import type { ProjectionDb, ProjectionProjectRecord } from "../af/projection-db";
import type { AfCall, AfInvokeFn, AfInvokerLike } from "../af/routes-table";
import { isAfdeskFeatureEnabled } from "../afdesk-flags";
import type { BotBrowserManager } from "../bots/browser/manager";
import { BotStore } from "../bots/core/bot-store";
import { parseProviderVaultRef } from "../bots/media/provider-secret";
import type { BotPlatformWiring } from "../bots/p45-wiring/adapters";
import type { P45RunDriver } from "../bots/p45-wiring/run-driver";
import type { ConnectorStore } from "../channels/connector-store";
import type { ConnectorSupervisor } from "../channels/connector-supervisor";
import type { ChannelGateway } from "../channels/gateway";
import { ChannelPairingStore, type PairingCodeDeliverySink } from "../channels/pairing-store";
import type { ConnectorRuntimeGate } from "../channels/runtime-gate";
import type { SignedWebhookIngress } from "../channels/webhook-ingress";
import type { ConnectorOAuthFlowManager } from "../connectors/oauth-flow";
import { rowToAutomation } from "../db/rows";
import { automations, sessions } from "../db/schema";
import { isBootHoldBlockedStartPath } from "../host/host-mode";
import { getRequestMobileSession } from "../network/ingress";
import type { PushDispatcher } from "../push/push-dispatcher";
import type { PushTokenStore } from "../push/push-store";
import { QaArtifactStore, QaNodeLeaseManager, QaService } from "../qa";
import { createQaSummaryReadPort } from "../qa/service";
import { QaEvidenceCollector } from "../qa-evidence";
import {
  type BotRealtimeBroadcaster,
  type BotRealtimeSink,
  createBotRealtimeBroadcaster,
} from "../realtime/bot-events";
import type { InboxSnapshot } from "../realtime/hub";
import { isRemoteRequest } from "../security";
import { ConnectorSecretVault } from "../security/connector-vault";
import type { AppServices } from "../services/container";
import { badRequest, ServiceError } from "../services/errors";
import { afProjectView, type PrepareProjectGit } from "../services/projects/af-projects";
import { createProjectCatalogPort } from "../services/projects/project-catalog-adapter";
import type { RunnerPort } from "../services/runner-port";
import { archivedSessionCounts, snapshotSessions } from "../services/sessions/archived";
import { sessionSnapshot } from "../services/sessions/snapshot";
import { createStudioRoutes } from "../studios/studio-routes";
import { generateToken } from "../token";
import { type AfRouteDeps, afCompositionsRoutes, afRoutes } from "./af";
import { afDiagnosticsRoutes } from "./af-diagnostics";
import { afIncidentsRoutes } from "./af-incidents";
import { afRetroRoutes } from "./af-retro";
import { agentConfigRoutes, sessionAgentConfigRoutes } from "./agent-config";
import { automationRoutes, projectAutomationRoutes } from "./automations";
import { apiBodyLimitMiddleware } from "./body-limit";
import { type BotRouteActor, createBotsRoutes } from "./bots";
import { createBotsGenUiRoutes } from "./bots-genui";
import { createBotsP45Routes } from "./bots-p45";
import { browserRoutes, sessionBrowserRoutes } from "./browser";
import { channelGatewayRoutes, webhookIngressRoutes } from "./channels";
import { createConnectorsRoutes } from "./connectors";
import { executionRoutes } from "./execution";
import { factoryRoutes, projectFactoryRoutes } from "./factory";
import { githubRoutes, projectGithubRoutes, prRoutes, sessionGithubRoutes } from "./github";
import { createHarnessProgressRoutes } from "./harness-progress";
import { createHostRoutes } from "./host";
import { imageRoutes } from "./images";
import { inboxRoutes } from "./inbox";
import { mcpMarketplaceRoutes } from "./mcp-marketplace";
import { mobileRoutes } from "./mobile";
import { authRoutes, type NetworkRouteContext, networkRoutes } from "./network";
import { conflictRoutes, orchestrationRoutes } from "./orchestration";
import { projectRoutes } from "./projects";
import { providerAccountRoutes } from "./provider-accounts";
import { createQaRoutes } from "./qa";
import { createQaNodeRoutes } from "./qa-node";
import { remoteImageRoutes } from "./remote-image";
import { searchRoutes } from "./search";
import { sessionFileRoutes } from "./session-files";
import { sessionRoutes } from "./sessions";
import { artifactRoutes, fileRoutes, providerRoutes, secretRoutes, setupRoutes } from "./system";
import { updateRoutes } from "./updates";
import { usageRoutes } from "./usage";
import { errorResponse, queryOf } from "./validate";
import { speechRoutes, voiceRoutes } from "./voice";
import { utilityRoutes, workbenchRoutes } from "./workbench";

export function resolveBotRouteActor(
  c: Parameters<typeof isRemoteRequest>[0],
): BotRouteActor | undefined {
  const mobile = getRequestMobileSession(c.req.raw);
  if (mobile) {
    if (mobile.scope === "mobile:standard") {
      return { kind: "mobile_owner", id: mobile.id ?? "mobile-human" };
    }
    if (mobile.scope === "mobile:readonly") {
      return { kind: "mobile_readonly", id: mobile.id ?? "mobile-readonly" };
    }
    if (mobile.scope === "desktop:attach") {
      return { kind: "desktop_owner", id: mobile.id ?? "desktop-attach" };
    }
    return undefined;
  }
  if (isRemoteRequest(c)) return undefined;
  return { kind: "desktop_owner", id: "local-human" };
}

export interface ApiContext {
  services: AppServices;
  /** The home runner's connection and every runner (`RunnerHub.status`). */
  runnerStatus: () => Pick<Snapshot, "runner" | "runners">;
  inboxSnapshot?: () => InboxSnapshot;
  afInboxCount?: () => number;
  isInboxReady?: () => boolean;
  startedAt: number;
  /** Stop the server (and optionally the runner) after the response is sent. */
  shutdown: (opts: { stopRunner: boolean }) => void;
  /** Network access (§15.1). */
  network: NetworkRouteContext;
  afGuard?: AfLegacyRouteGuard;
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  inboxState?: AfInboxState;
  projectionStatus?: () => "pending" | "unavailable" | "ready";
  refreshProjectDisplay?: (project?: ProjectionProjectRecord) => void;
  prepareProjectGit?: PrepareProjectGit;
  refreshProjection?: () => Promise<void>;
  getContainment?: ReturnType<typeof createContainmentReader>["cached"];
  getDoctorScope?: ReturnType<typeof createContainmentReader>["diagnostics"];
  afInvoker?: AfInvokerLike;
  botDb?: DatabaseSync;
  botRunDriver?: P45RunDriver;
  botBrowserManager?: BotBrowserManager;
  botPlatform?: BotPlatformWiring;
  botRealtimeHub?: BotRealtimeSink;
  botBroadcaster?: BotRealtimeBroadcaster;
  /** Paired-phone push registrations and the sender behind them (off unless configured). */
  pushStore?: PushTokenStore;
  push?: PushDispatcher;
  qaService?: QaService;
  qaArtifactStore?: QaArtifactStore;
  qaNodeLease?: QaNodeLeaseManager;
  qaDispatchEnabled?: boolean | (() => boolean);
  hostMode?: HostMode | (() => HostMode);
  headlessHost?: boolean;
  instanceId?: string;
  hostResume?: () => Promise<HostResumeResponse>;
  runner?: RunnerPort;
  hostId?: string | (() => string | Promise<string>);
  getMachineStateRoot?: () => string | null | Promise<string | null>;
  diagnostics?: AfDiagnosticsTracker;
  incidentTrackingStore?: IncidentTrackingStore;
  channelPairingStore?: ChannelPairingStore;
  channelGateway?: ChannelGateway;
  deliverChannelPairingCode?: PairingCodeDeliverySink;
  webhookIngress?: SignedWebhookIngress;
  connectorStore?: ConnectorStore;
  connectorVault?: ConnectorSecretVault;
  connectorSupervisor?: ConnectorSupervisor;
  connectorRuntimeGate?: ConnectorRuntimeGate;
  connectorOAuthManager?: ConnectorOAuthFlowManager;
  serverPort?: () => number;
  onAfterOp?: (op: string) => void | Promise<void>;
  testMode?: boolean;
  log?: (message: string) => void;
}

/**
 * HTTP API mounted at `/api`. Routes are chained so `AppType` carries their types for the
 * Hono RPC client used by the web app. Request and response shapes live in
 * `@codeden/contracts` (`api.ts`).
 */
export function createApi(ctx: ApiContext) {
  const s = ctx.services;
  const afGuard = ctx.afGuard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  const getConfiguredProjectionDb = (): ProjectionDb | null | undefined => {
    if (typeof ctx.projectionDb === "function") return ctx.projectionDb();
    if (ctx.projectionDb !== undefined) return ctx.projectionDb;
    return s.projectionDb;
  };
  const getProjectionDb = (): ProjectionDb | null | undefined =>
    ctx.projectionStatus && ctx.projectionStatus() !== "ready" ? null : getConfiguredProjectionDb();
  const inboxProjectionDb = (): ProjectionDb | null | undefined =>
    ctx.isInboxReady
      ? ctx.isInboxReady()
        ? getConfiguredProjectionDb()
        : null
      : getProjectionDb();
  const projectView = () =>
    afProjectView(s.projects.list({ includeArchived: true }), getProjectionDb(), s.db, s.store);
  let lastSnapshotTime = Number.NEGATIVE_INFINITY;
  const afInvoker = ctx.afInvoker ?? s.afInvoker ?? ((call: AfCall) => af(call));
  const afInvokeFn: AfInvokeFn =
    typeof afInvoker === "function"
      ? afInvoker
      : (call) => (afInvoker as { readonly af: AfInvokeFn }).af(call);
  const getMachineStateRoot = async (): Promise<string | null> => {
    if (ctx.getMachineStateRoot) return ctx.getMachineStateRoot();
    return process.env.AGENT_FLOW_STATE_ROOT?.trim() || null;
  };

  const diagnostics = ctx.diagnostics ?? new AfDiagnosticsTracker();
  const incidentTrackingStore =
    ctx.incidentTrackingStore ?? new FileIncidentTrackingStore(s.paths.home);
  const channelPairingStore =
    ctx.channelPairingStore ??
    new ChannelPairingStore({ filePath: join(s.paths.home, "channel-pairings.json") });
  const connectorVault =
    ctx.connectorVault ??
    ctx.botPlatform?.connectorVault ??
    new ConnectorSecretVault({
      homeDir: s.paths.home,
      secretStore: s.secrets,
    });
  // Captured QA images live under `<home>/qa-evidence` (or `AFDESK_QA_ARTIFACT_ROOT`). The root is
  // only enforced on submit, and only served from, when that directory exists on this host.
  const qaArtifactRoot =
    process.env.AFDESK_QA_ARTIFACT_ROOT?.trim() || join(s.paths.home, "qa-evidence");
  const qaArtifactRootExists = existsSync(qaArtifactRoot);
  const qaEvidenceCollector = new QaEvidenceCollector({
    db: s.db,
    ...(qaArtifactRootExists ? { artifactRootDir: qaArtifactRoot } : {}),
  });
  const qaArtifactStore =
    ctx.qaArtifactStore ?? new QaArtifactStore({ db: s.db, artifactRootDir: qaArtifactRoot });
  if (qaArtifactRootExists && !ctx.qaArtifactStore) {
    qaArtifactStore.cleanupOrphans();
  }
  const qaService =
    ctx.qaService ??
    new QaService({
      db: s.db,
      artifactStore: qaArtifactStore,
      getProjectionDb,
      eventStore: s.store,
      dispatchEnabled: ctx.qaDispatchEnabled,
    });
  const qaNodeLease =
    ctx.qaNodeLease ??
    new QaNodeLeaseManager({
      db: s.db,
      qaService,
      artifactStore: qaArtifactStore,
    });
  const networkRouteCtx: NetworkRouteContext = {
    ...ctx.network,
    flags: s.flags,
    onQaNodePaired: ({ sessionId, label }) => {
      qaNodeLease.registerNode({ sessionId, label });
    },
    onSessionRevoked: (sessionId) => {
      qaNodeLease.revokeNodeBySessionId(sessionId);
    },
    onAllSessionsRevoked: () => {
      qaNodeLease.revokeAllNodes();
    },
  };
  const botBroadcaster =
    ctx.botBroadcaster ??
    (ctx.botRealtimeHub
      ? createBotRealtimeBroadcaster({ hub: ctx.botRealtimeHub, store: s.store })
      : undefined);
  const resolveProjectPath = async (id: string): Promise<string | undefined> => {
    const trimmed = id.trim();
    if (
      trimmed.length === 0 ||
      trimmed.includes("/") ||
      trimmed.includes("\\") ||
      trimmed.includes("..")
    ) {
      return undefined;
    }
    const view = projectView();
    const projectedPath = view.active ? view.projected(trimmed)?.path : undefined;
    if (projectedPath) return projectedPath;
    try {
      return s.projects.get(trimmed).path;
    } catch (error) {
      if (error instanceof ServiceError && error.status === 404) return undefined;
      throw error;
    }
  };
  const currentReservedPorts = (): readonly number[] => {
    const port = ctx.serverPort?.();
    return typeof port === "number" && Number.isInteger(port) && port >= 1 && port <= 65535
      ? [port]
      : [];
  };
  const afDeps: AfRouteDeps = {
    af: afInvokeFn,
    projection: {
      isReady: () =>
        ctx.projectionStatus?.() === "pending"
          ? "pending"
          : Boolean(getProjectionDb()?.isInitialized()),
      getProjects: async () => {
        const pdb = getProjectionDb();
        return pdb?.isInitialized() ? pdb.getProjects() : [];
      },
      getRun: async (project, run) => {
        const pdb = getProjectionDb();
        return pdb?.isInitialized() ? pdb.getRun(project, run) : null;
      },
      getRuns: async (project) => {
        const pdb = getProjectionDb();
        return pdb?.isInitialized() ? pdb.getRuns(project) : [];
      },
    },
    resolveProjectPath: async (idOrPath: string) => {
      const view = projectView();
      return view.active ? view.projected(idOrPath)?.path : undefined;
    },
    hostId: ctx.hostId ?? "",
    homeDir: s.paths.home,
    testMode: ctx.testMode ?? process.env.AFDESK_TEST === "1",
    diagnostics,
    resolvePreStartProvider: async (requested) =>
      s.quotaFailover.pickAfPreStartProvider(requested).providerId,
    onAfterOp: (op, opCtx) => {
      if (
        op === "merge" &&
        opCtx &&
        (opCtx.code !== 0 || opCtx.timedOut) &&
        typeof opCtx.input.project === "string" &&
        typeof opCtx.input.run === "string"
      ) {
        s.prObserver?.invalidatePr(opCtx.input.project, opCtx.input.run);
      }
      return ctx.onAfterOp?.(op);
    },
    log: ctx.log,
  };

  const instanceId = ctx.instanceId ?? generateToken(16);
  const currentHostMode = (): HostMode =>
    typeof ctx.hostMode === "function" ? ctx.hostMode() : (ctx.hostMode ?? "normal");
  const headlessHost = ctx.headlessHost ?? isAfdeskFeatureEnabled(s.flags, "headlessHost");

  return (
    new Hono()
      .onError((error, c) => errorResponse(error, c, ctx.log))
      .use("*", apiBodyLimitMiddleware())
      .use("*", async (c, next) => {
        if (
          currentHostMode() === "boot-hold" &&
          isBootHoldBlockedStartPath(c.req.method, c.req.path)
        ) {
          return c.json(
            {
              error: {
                code: "host_boot_hold",
                message: "Host is in boot-hold mode; resume the host before starting new work.",
              },
            },
            409,
          );
        }
        await next();
      })
      .get("/health", (c) => {
        const body: HealthResponse = {
          ok: true,
          name: "agentflow",
          version: CODEDEN_VERSION,
          uptimeSec: (Date.now() - ctx.startedAt) / 1000,
          instanceId,
          hostMode: currentHostMode(),
        };
        return c.json(body);
      })
      .route(
        "/host",
        createHostRoutes({
          getStatus: () => {
            const mode = currentHostMode();
            return {
              mode,
              headlessHost,
              canResume: mode === "boot-hold",
              instanceId,
            };
          },
          resume: async () => {
            if (!ctx.hostResume) {
              throw new ServiceError(
                500,
                "host_resume_unavailable",
                "Host resume handler is not configured",
              );
            }
            return ctx.hostResume();
          },
          log: ctx.log,
        }),
      )
      .get("/snapshot", async (c) => {
        const projection = getProjectionDb();
        const showStateRoot =
          projection?.isInitialized() || ctx.projectionStatus?.() === "unavailable";
        const machineStateRoot = showStateRoot ? await getMachineStateRoot() : null;
        lastSnapshotTime = Math.max(lastSnapshotTime + 1, Date.now());
        return c.json(
          buildSnapshot(
            ctx,
            getProjectionDb(),
            new Date(lastSnapshotTime).toISOString(),
            machineStateRoot,
            ctx.getContainment?.(),
            inboxProjectionDb,
            currentHostMode(),
            ctx.getDoctorScope?.(),
          ),
        );
      })
      .get("/activity", (c) => c.json(buildActivity(ctx, inboxProjectionDb)))
      .route(
        "/af/diagnostics",
        afDiagnosticsRoutes({
          diagnostics,
          af: afInvokeFn,
          homeDir: s.paths.home,
          getProjectionDb: getConfiguredProjectionDb,
          log: ctx.log,
        }),
      )
      .route(
        "/af/incidents",
        afIncidentsRoutes({
          af: afInvokeFn,
          homeDir: s.paths.home,
          diagnostics,
          trackingStore: incidentTrackingStore,
          log: ctx.log,
        }),
      )
      .route(
        "/af/retro",
        afRetroRoutes({
          af: afInvokeFn,
          resolveProjectPath,
          incidentTrackingStore,
        }),
      )
      .route("/af/compositions", afCompositionsRoutes(afDeps))
      .route("/", afRoutes(afDeps))
      .get("/af/state", async (c) => {
        const machineStateRoot = await getMachineStateRoot();
        return c.json(
          buildAfState(
            getProjectionDb(),
            machineStateRoot,
            ctx.getContainment?.(),
            ctx.log,
            ctx.getDoctorScope?.(),
            ctx.inboxState,
            s.paths.home,
          ),
        );
      })
      // A session's transcript: whole, or its latest root turns a page at a time (`?turns=`).
      .get("/sessions/:id/snapshot", queryOf(SessionSnapshotQuery), (c) => {
        const snapshot = sessionSnapshot(s, c.req.param("id"), c.req.valid("query"));
        return c.json({ ...snapshot, session: projectView().publicSession(snapshot.session) });
      })
      .route(
        "/projects",
        projectRoutes(
          s,
          afGuard,
          getProjectionDb,
          ctx.refreshProjectDisplay,
          ctx.prepareProjectGit,
        ),
      )
      .route("/execution", executionRoutes(s))
      .route("/projects", projectGithubRoutes(s))
      .route("/projects", projectFactoryRoutes(s))
      .route("/factory", factoryRoutes(s))
      .route("/prs", prRoutes(s))
      .route("/github", githubRoutes(s))
      .route("/sessions", sessionGithubRoutes(s))
      .route(
        "/sessions",
        sessionRoutes(s, ctx.network.token, afGuard, ctx.prepareProjectGit, afInvokeFn),
      )
      .route("/sessions", workbenchRoutes(s, afGuard))
      .route("/sessions", sessionBrowserRoutes(s, { reservedPorts: currentReservedPorts }))
      .route("/browser", browserRoutes(s))
      .route("/images", imageRoutes(s))
      .route("/agent-config", agentConfigRoutes(s))
      .route(
        "/mcp-marketplace",
        mcpMarketplaceRoutes({
          service: s.mcpMarketplace,
          resolveActor: resolveBotRouteActor,
        }),
      )
      .route("/voice", voiceRoutes(s))
      .route("/", speechRoutes(s))
      .route("/sessions", sessionAgentConfigRoutes(s))
      .route("/sessions", sessionFileRoutes(s))
      .route("/utility", utilityRoutes(s))
      .route(
        "/inbox",
        inboxRoutes(s, afGuard, {
          projectionDb: () => inboxProjectionDb() ?? undefined,
          computeOptions: { state: ctx.inboxState },
        }),
      )
      .route(
        "/orchestration",
        orchestrationRoutes(s, {
          projectionDb: getProjectionDb,
          prepareProjectGit: ctx.prepareProjectGit,
          refreshProjection: ctx.refreshProjection,
        }),
      )
      .route("/conflicts", conflictRoutes(s))
      .route("/automations", automationRoutes(s))
      .route("/projects", projectAutomationRoutes(s))
      .route("/usage", usageRoutes(s))
      .route(
        "/studios",
        createStudioRoutes({
          store: s.studios,
          resolveVerifiedActor: (c) => {
            const mobile = getRequestMobileSession(c.req.raw);
            if (mobile) {
              if (mobile.scope === "mobile:standard" || mobile.scope === "desktop:attach") {
                return { kind: "human", id: mobile.id ?? "mobile-human" };
              }
              return undefined;
            }
            if (isRemoteRequest(c)) return undefined;
            return { kind: "human", id: "local-human" };
          },
          log: ctx.log,
        }),
      )
      .route(
        "/bots",
        createBotsRoutes({
          db: ctx.botDb,
          runDriver: ctx.botRunDriver,
          botBrowserManager: ctx.botBrowserManager,
          botPlatform: ctx.botPlatform,
          biometricKeyFor: (deviceId) =>
            ctx.network.network.store.liveSessions().find((record) => record.id === deviceId)
              ?.biometricPublicKey,
          broadcaster: botBroadcaster,
          runner: ctx.runner ?? s.runner,
          mcpTokens: s.mcpTokens,
          secrets: s.secrets,
          settings: s.settings,
          quotaFailover: s.quotaFailover,
          resolveAccountEnv: (accountId) =>
            s.providerAccounts.resolveAccountEnvForExecution(accountId),
          projectionDb: getProjectionDb,
          projectCatalog: createProjectCatalogPort({
            projects: s.projects,
            db: s.db,
            store: s.store,
            getProjectionDb,
          }),
          homeDir: s.paths.home,
          qaSummaryReadPort: createQaSummaryReadPort(qaService),
          getDoctorScope: ctx.getDoctorScope,
          hostMode: currentHostMode,
          resolveActor: resolveBotRouteActor,
        }),
      )
      .route(
        "/bots",
        createBotsP45Routes({
          db: ctx.botDb,
          homeDir: s.paths.home,
          botPlatform: ctx.botPlatform,
          broadcaster: botBroadcaster,
          hostMode: currentHostMode,
          resolveActor: resolveBotRouteActor,
        }),
      )
      .route(
        "/bots",
        createBotsGenUiRoutes({
          db: ctx.botDb,
          broadcaster: botBroadcaster,
          resolveActor: resolveBotRouteActor,
        }),
      )
      .route(
        "/channels",
        channelGatewayRoutes({
          pairingStore: channelPairingStore,
          gateway: ctx.channelGateway,
          connectorStore: ctx.connectorStore,
          connectorVault,
          connectorSupervisor: ctx.connectorSupervisor,
          runtimeGate: ctx.connectorRuntimeGate,
          webhookIngress: ctx.webhookIngress,
          db: ctx.botDb,
          flags: s.flags,
          getProjectionDb,
          resolveProjectPath,
          af: afInvokeFn,
          deliverPairingCode: ctx.deliverChannelPairingCode,
          log: ctx.log,
        }),
      )
      .route(
        "/connectors",
        createConnectorsRoutes({
          db: ctx.botDb ?? s.db.$client,
          vault: connectorVault,
          store: ctx.connectorStore,
          runtimeGate: ctx.connectorRuntimeGate,
          supervisor: ctx.connectorSupervisor,
          oauthManager: ctx.connectorOAuthManager,
          log: ctx.log,
        }),
      )
      .route(
        "/qa",
        createQaRoutes({
          service: qaService,
          artifactStore: qaArtifactStore,
          log: ctx.log,
        }),
      )
      .route(
        "/qa-node",
        createQaNodeRoutes({
          leaseManager: qaNodeLease,
          log: ctx.log,
        }),
      )
      .route(
        "/",
        createHarnessProgressRoutes({
          qaEvidence: qaEvidenceCollector,
          getProjectionDb,
          resolveActor: resolveBotRouteActor,
          log: ctx.log,
        }),
      )
      .route("/webhooks", webhookIngressRoutes(ctx.webhookIngress, ctx.connectorRuntimeGate))
      .route("/search", searchRoutes(s))
      .route("/setup", setupRoutes(s))
      .route("/providers", providerRoutes(s))
      .route("/provider-accounts", providerAccountRoutes(s))
      .route("/updates", updateRoutes(s))
      .route("/artifacts", artifactRoutes(s))
      .route("/remote-image", remoteImageRoutes())
      .route(
        "/secrets",
        secretRoutes(s, {
          listProviderSecretKeys:
            (ctx.botDb ?? s.botDb)
              ? () => {
                  const targetDb = ctx.botDb ?? s.botDb;
                  if (!targetDb?.isOpen) return [];
                  const botStore = new BotStore(targetDb, { skipSchemaInit: true });
                  return botStore
                    .listProviderVaultRefs()
                    .map((ref) => parseProviderVaultRef(ref))
                    .filter((key): key is ProviderSecretKey => key !== null);
                }
              : undefined,
        }),
      )
      .route("/network", networkRoutes(networkRouteCtx))
      .route("/auth", authRoutes(networkRouteCtx))
      .route(
        "/mobile",
        mobileRoutes({
          network: ctx.network.network,
          tailscale: ctx.network.tailscale,
          pushStore: ctx.pushStore,
          push: ctx.push,
        }),
      )
      .route("/", fileRoutes(s))
      .get("/settings", (c) => c.json(s.settings.get()))
      .patch("/settings", async (c) => {
        const patch = (await c.req.json().catch(() => undefined)) as SettingsPatch | undefined;
        if (!patch || typeof patch !== "object" || Array.isArray(patch)) {
          throw badRequest("Expected a JSON object");
        }
        if (
          patch.providers !== undefined &&
          typeof patch.providers === "object" &&
          patch.providers !== null &&
          "httpEndpointHosts" in patch.providers &&
          patch.providers.httpEndpointHosts !== undefined
        ) {
          const actor = resolveBotRouteActor(c);
          if (actor?.kind !== "desktop_owner") {
            return c.json(
              {
                error: {
                  code: "desktop_owner_required",
                  message:
                    "Changing provider HTTP endpoint allowlist requires a desktop owner session",
                },
              },
              403,
            );
          }
        }
        const before = s.settings.get().providers;
        const factoryWasEnabled = isAfdeskFeatureEnabled(s.flags, "factory");
        let settings: ReturnType<typeof s.settings.update>;
        try {
          settings = s.settings.update(patch);
        } catch (error) {
          return c.json({ error: { code: "invalid_settings", message: String(error) } }, 400);
        }
        const factoryIsEnabled = isAfdeskFeatureEnabled(s.flags, "factory");
        s.store.append([{ type: "settings.updated", sessionId: null, payload: { settings } }]);
        if (!factoryWasEnabled && factoryIsEnabled) {
          s.factory.start();
        } else if (factoryWasEnabled && !factoryIsEnabled) {
          s.factory.stop();
        }
        if (patch.imageGeneration) s.images.invalidate();
        // A role moved to another provider gets a fresh session there (§8.1). Stopping the old
        // one can take the runner a while, so the response doesn't wait for it; failures are
        // logged by the role sessions.
        if (patch.providers) void s.orchestration.roles.applyProviderSettings(before);
        return c.json(settings);
      })
      .post("/shutdown", async (c) => {
        const body = (await c.req.json().catch(() => ({}))) as { stopRunner?: boolean };
        ctx.shutdown({ stopRunner: body.stopRunner === true });
        return c.json({ ok: true as const });
      })
  );
}

export type ApiRoutes = ReturnType<typeof createApi>;

function buildSnapshot(
  ctx: ApiContext,
  projectionDb: ProjectionDb | null | undefined,
  generatedAt: string,
  machineStateRoot: string | null,
  containment: string | undefined,
  inboxProjectionDb: () => ProjectionDb | null | undefined,
  hostMode: HostMode,
  doctorScope?: DoctorScopeSnapshot,
): Snapshot {
  const s = ctx.services;
  // Read the head first: anything appended later arrives through the WebSocket.
  const seq = s.store.headSeq();
  const liveInbox = ctx.inboxSnapshot?.();
  const projects = afProjectView(
    s.projects.list({ includeArchived: true }),
    projectionDb,
    s.db,
    s.store,
  );
  const mappedArchivedCounts: Record<string, number> = {};
  for (const [id, count] of Object.entries(archivedSessionCounts(s.db))) {
    const projectId = projects.publicId(id);
    mappedArchivedCounts[projectId] = (mappedArchivedCounts[projectId] ?? 0) + count;
  }
  return {
    seq,
    serverVersion: CODEDEN_VERSION,
    generatedAt,
    settings: s.settings.get(),
    projects: projects.active ? projects.list() : s.projects.list(),
    sessions: snapshotSessions(s.db).map(projects.publicSession),
    archivedSessionCounts: mappedArchivedCounts,
    inbox:
      liveInbox?.items ??
      listMergedInbox(s, { status: "open" }, inboxProjectionDb, {
        state: ctx.inboxState,
        attachLoop: s.afRuntime?.attachLoop,
        progressLoop: s.afRuntime?.progressLoop,
        conflictTracker: s.afRuntime?.conflictTracker,
      }),
    ...(liveInbox?.afInboxVersion ? { afInboxVersion: liveInbox.afInboxVersion } : {}),
    automations: isAfdeskFeatureEnabled(s.flags, "automations")
      ? s.db.select().from(automations).all().map(rowToAutomation)
      : [],
    scheduled: isAfdeskFeatureEnabled(s.flags, "automations")
      ? s.orchestration.automation.listScheduledRuns(null, 20)
      : [],
    roleSessions: s.orchestration.roles.refs(),
    af:
      projects.active || machineStateRoot !== null
        ? buildAfState(
            projectionDb,
            machineStateRoot,
            containment,
            ctx.log,
            doctorScope,
            ctx.inboxState,
            s.paths.home,
          )
        : undefined,
    hostMode,
    features: {
      automations: isAfdeskFeatureEnabled(s.flags, "automations"),
    },
    ...ctx.runnerStatus(),
  };
}

/** Running and waiting sessions and open inbox items, for the desktop tray and badge (§17). */
function buildActivity(
  ctx: ApiContext,
  inboxProjectionDb: () => ProjectionDb | null | undefined,
): ActivitySummary {
  const s = ctx.services;
  const active = s.db
    .select({ status: sessions.status })
    .from(sessions)
    .where(inArray(sessions.status, ["starting", "running", "waiting"]))
    .all() as Array<{ status: Session["status"] }>;
  if (ctx.afInboxCount) {
    return { ...summarizeActivity(active, []), inbox: s.inbox.countOpen() + ctx.afInboxCount() };
  }
  const mergedCounts = getMergedInboxCounts(s, inboxProjectionDb, {
    state: ctx.inboxState,
    attachLoop: s.afRuntime?.attachLoop,
    progressLoop: s.afRuntime?.progressLoop,
    conflictTracker: s.afRuntime?.conflictTracker,
  });
  const open = Array.from({ length: mergedCounts.open }, () => ({
    status: "open" as const,
  }));
  return summarizeActivity(active, open);
}
