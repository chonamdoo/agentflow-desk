import { existsSync, rmSync } from "node:fs";
import {
  CODEDEN_VERSION,
  EventEnvelope,
  HOME_RUNNER_ID,
  type InboxDismissFilter,
  type ServerLock,
  type Session,
  TerminalQuery,
} from "@codeden/contracts";
import { ImageEngineRegistry } from "@codeden/providers";
import { createAdaptorServer, upgradeWebSocket } from "@hono/node-server";
import { Hono } from "hono";
import { WebSocketServer } from "ws";
import { computeAfInboxItems, isAfInboxId } from "./af/inbox";
import { createAfInvoker } from "./af/invoke";
import {
  type AfInboxOriginInfo,
  type AfLegacyGuardBacking,
  type AfLegacyRouteGuard,
  type AfRunDesired,
  type AfRunStatus,
  canonicalPath,
  createAfLegacyRouteGuard,
  DEFAULT_AF_LEGACY_GUARD,
} from "./af/legacy-guard";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectEntry,
  ProjectionDb,
  projectionDbPath,
} from "./af/projection-db";
import { Projector } from "./af/projector";
import type { AfInvokeFn, AfInvokerLike } from "./af/routes-table";
import {
  type AfdeskFlagOverrides,
  isAfdeskFeatureEnabled,
  resolveAfdeskFlags,
} from "./afdesk-flags";
import { contentSecurityPolicy } from "./content-security";
import { type Database, openDatabase } from "./db/client";
import { EventStore } from "./events/store";
import type { ExecutionBackend } from "./execution/backend";
import { DockerBackend } from "./execution/docker/backend";
import { SandboxService } from "./execution/sandboxes";
import { writeJsonFile } from "./json-file";
import { createMcpHandler } from "./mcp/endpoint";
import { NetworkAccess } from "./network/access";
import type { InterfaceMap } from "./network/addresses";
import { HttpListener } from "./network/listener";
import { RemoteAccessStore } from "./network/store";
import { ensureHome, type HomePaths } from "./paths";
import { BROWSER_LOOPBACK_ONLY_PATHS, mountBrowserSockets } from "./realtime/browser-routes";
import { WsHub } from "./realtime/hub";
import { TerminalBridge } from "./realtime/terminals";
import { createApi } from "./routes/api";
import { findWebDir, mountWeb } from "./routes/static";
import type { RunnerClient } from "./runner/client";
import { RunnerHub } from "./runner/hub";
import {
  defaultRunnerLaunch,
  type RunnerLaunchConfig,
  type RunnerStartTimeouts,
} from "./runner/launcher";
import { loopbackOrigins, securityMiddleware } from "./security";
import { type AppServices, createServices, type ServicesOptions } from "./services/container";
import { ServiceError } from "./services/errors";
import { type Exec, runTool } from "./services/exec";
import { FILE_RESET_NOTICES, reportFileReset } from "./services/file-reset-notice";
import { afProjectView } from "./services/projects/af-projects";
import { SearchBackfill } from "./services/search/backfill";
import { createSecretStore, MemorySecretStore, type SecretStore } from "./services/secrets";
import { sessionWorkdir } from "./services/sessions/workdir";
import type { Locate } from "./services/setup/tool-lookup";
import type { UtilityService } from "./services/utility";
import { SettingsStore } from "./settings-store";

export interface StartServerOptions {
  /**
   * Port to listen on: 127.0.0.1, or 0.0.0.0 while network access is on (§15.1). 0 picks a
   * free port; a later switch keeps the port.
   */
  port: number;
  /** Data directory (`~/.codeden` by default; resolve it with `resolveHome`). */
  dataDir: string;
  /** Per-install token required on every request (§15). */
  token: string;
  /**
   * How to start the runner. `undefined` = auto-detect (bundle or monorepo source),
   * `false` = don't use a runner (tests, UI-only work).
   */
  runner?: RunnerLaunchConfig | false;
  /** How long to wait for a runner this server spawns (tests shorten the slow-start note). */
  runnerStartTimeouts?: RunnerStartTimeouts;
  /**
   * No command to the runner gives up sooner than this (tests on a busy machine raise it above
   * the product's 5-30 s deadlines). Default: each command's own deadline.
   */
  runnerRequestTimeoutFloorMs?: number;
  /** Load the scripted Fake provider in the runner (development and tests). */
  enableFakeProvider?: boolean;
  /**
   * Load the real Claude Code, Codex and OpenCode adapters in a runner this server starts.
   * Default true, unless `CODEDEN_BUILTIN_PROVIDERS=0` (the server test suite sets it).
   */
  builtinProviders?: boolean;
  /**
   * Run OpenCode from this executable in a runner this server starts (`--opencode`): an
   * install outside PATH, or the fake OpenCode in tests.
   */
  openCodeExecutable?: string;
  /** Built web assets to serve; auto-detected when omitted. */
  webDir?: string;
  /** Extra allowed origins, e.g. the Vite dev server. */
  allowedOrigins?: string[];
  /** Drizzle migrations folder; auto-detected when omitted. */
  migrationsDir?: string;
  /** Wait for the runner handshake before resolving. Default false. */
  waitForRunner?: boolean;
  /** Called when a client requests shutdown via the API (the CLI exits the process). */
  onShutdownRequest?: () => void;
  /** Secret storage: the OS keychain by default; `"memory"` for tests. */
  secrets?: SecretStore | "memory";
  /** Utility-model jobs (§7.4); one-shots through the runner's providers by default. */
  utility?: UtilityService;
  /** Runs CLI tools (detection, git); injectable for tests. */
  exec?: Exec;
  /** Finds claude, codex and gh for the setup checks; injectable for tests. */
  locate?: Locate;
  /**
   * Picks up PATH changes before a setup re-check (default: the Windows registry's `Path`).
   * Tests that pin PATH pass a no-op.
   */
  refreshPath?: () => Promise<unknown>;
  /** User home for provider config files and the default clone folder. */
  userHome?: string;
  /** Where clones go by default (`~/codeden-projects`). */
  projectsDir?: string;
  /** How long `ask_user` waits for an answer before returning "pending" (default 4 min). */
  askUserWaitMs?: number;
  /** Batching window for live UI updates (default 40ms). */
  realtimeFlushMs?: number;
  /**
   * Image engines for `generate_image` (§12.5). Default: Codex, Gemini and OpenAI, or none
   * when built-in providers are off (`CODEDEN_BUILTIN_PROVIDERS=0`, the server test suite).
   */
  imageEngines?: ImageEngineRegistry;
  /** Cloud voice API base URLs (tests). */
  voice?: { elevenLabsBaseUrl?: string; openAiBaseUrl?: string };
  /** Local Whisper downloads and runtime (tests). */
  localStt?: ServicesOptions["localStt"];
  /** Orchestration seams and timings (§8): GitHub/automation ports, wake debounce, ask_pm wait. */
  orchestration?: ServicesOptions["orchestration"];
  /**
   * GitHub (§9): API transport and poll intervals for tests, and `sync: false` to skip
   * background polling (default on unless `CODEDEN_GITHUB_SYNC=0`).
   */
  github?: ServicesOptions["github"] & { sync?: boolean };
  /** Automations (§10): clock, scheduler timings and file rescans for tests. */
  automations?: ServicesOptions["automations"];
  /** Factory loop (§10.1): tick interval, background ticking, a scripted GitHub for tests. */
  factory?: ServicesOptions["factory"];
  /** Run first-run detection in the background on launch (default true). */
  checkSetupOnStart?: boolean;
  /**
   * How the hosting process was started and how it restarts into another CodeDen version
   * (§16). The `codeden` CLI passes it; without it the server counts as running from source.
   */
  selfUpdate?: ServicesOptions["selfUpdate"];
  /** Update check transport and interval (tests). */
  updates?: ServicesOptions["updates"];
  /** Worktree cleanup clock and sweep timings (tests). */
  worktreeCleanup?: ServicesOptions["worktreeCleanup"];
  /** Automatic retry waits (tests). */
  autoRetry?: ServicesOptions["autoRetry"];
  /** Clone URLs and brokered git credentials for sandbox runners (tests inject one). */
  gitBroker?: ServicesOptions["gitBroker"];
  /**
   * Execution backends for projects whose sessions run in sandboxes (`docs/remote-runners.md`
   * §5): Docker through the `docker` CLI by default; tests script one.
   */
  executionBackends?: { docker?: ExecutionBackend };
  /** How long a new sandbox's runner may take to answer (default 2 minutes). */
  sandboxConnectTimeoutMs?: number;
  /** Network interfaces for the address list (tests). */
  networkInterfaces?: () => InterfaceMap;
  afdeskFlags?: AfdeskFlagOverrides;
  afLegacyGuard?: AfLegacyRouteGuard;
  afInvoker?: AfInvokerLike;
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  hostId?: string | (() => string | Promise<string>);
  testMode?: boolean;
  log?: (message: string) => void;
}

export interface RunningServer {
  port: number;
  /** Base URL, e.g. `http://127.0.0.1:4317`. */
  url: string;
  /** URL that authenticates the browser on first load. */
  launchUrl: string;
  paths: HomePaths;
  store: EventStore;
  database: Database;
  services: AppServices;
  /** The home runner's client (none when the runner is off). */
  runner: RunnerClient | undefined;
  /** Every runner the server drives, and which one serves each session. */
  runners: RunnerHub;
  /** Network access (§15.1): the switch, password, remote sessions and the listener binding. */
  network: NetworkAccess;
  projectionDb?: ProjectionDb | null;
  afInvoker?: AfInvokerLike;
  afGuard?: AfLegacyRouteGuard;
  projector?: Projector;
  broadcastResync?: (
    reason?: "gap" | "too_far_behind" | "server_restarted" | "projection_updated",
  ) => void;
  getProjectionSnapshot?: () => AfBoardAllSnapshot | null;
  /** Stop listening and disconnect from the runner (which keeps running). */
  close(opts?: { stopRunner?: boolean }): Promise<void>;
}

export function createLiveAfLegacyGuard(
  projectionDb: ProjectionDb,
  afInvoker: AfInvokeFn,
  homeDir: string,
  workerIsHosted: (session: Session) => Promise<boolean> = async () => false,
): AfLegacyRouteGuard {
  const sessionRun = (session: Session): string | null => {
    const s = session as { af_run?: string | null; afScope?: { run?: string | null } | null };
    return s.af_run ?? s.afScope?.run ?? null;
  };

  const runStatus = (runId: string, session?: Session): AfRunStatus | null => {
    for (const proj of projectionDb.getProjects()) {
      const run = projectionDb.getRun(proj.id, runId);
      if (!run) continue;
      const scope = session?.afScope;
      const attempt = run.row.attempt;
      const hasLiveWorker =
        !!session &&
        sessionRun(session) === runId &&
        !session.archivedAt &&
        (session.status === "idle" ||
          session.status === "running" ||
          session.status === "waiting" ||
          session.status === "interrupted") &&
        (scope?.role === undefined || scope.role === "worker") &&
        (!attempt || (scope?.attempt === attempt.n && scope.task === attempt.task)) &&
        run.desired === "live" &&
        run.row.intent_pending === false &&
        (run.card_state === "WORKING" || run.card_state === "NEEDS_YOU");
      return {
        run: run.run,
        projectId: run.project,
        desired: (run.desired as AfRunDesired) ?? "unknown",
        hasLiveWorker,
        worktree: run.row.worktree ?? null,
      };
    }
    return null;
  };

  const registeredWorktrees = (): readonly string[] => {
    const list: string[] = [];
    for (const proj of projectionDb.getProjects()) {
      for (const run of projectionDb.getRuns(proj.id)) {
        if (run.row?.worktree) {
          list.push(run.row.worktree);
        }
      }
    }
    return list;
  };

  const isAfProject = (projectId: string, projectPath?: string | null): boolean => {
    const projects = projectionDb.getProjects();
    const canonTarget = projectPath ? canonicalPath(projectPath) : null;
    return projects.some(
      (p) => p.id === projectId || (canonTarget !== null && canonicalPath(p.path) === canonTarget),
    );
  };

  const inboxOrigin = (id: string): AfInboxOriginInfo => ({
    afOrigin: isAfInboxId(id),
  });

  const afInboxIdsForFilter = (filter: InboxDismissFilter): readonly string[] => {
    const items = computeAfInboxItems(projectionDb, filter);
    return items.map((i) => i.id);
  };

  const resolveProjectCwd = (runId: string, session: Session): string => {
    for (const proj of projectionDb.getProjects()) {
      if (projectionDb.getRun(proj.id, runId)) {
        return proj.path;
      }
    }
    return sessionWorkdir(session) || homeDir;
  };

  const abortRun = async (runId: string, session: Session): Promise<boolean> => {
    const cwd = resolveProjectCwd(runId, session);
    const res = await afInvoker({
      argv: ["abort", "--run", runId],
      cwd,
      kind: "write",
      human: true,
    });
    if (res.timedOut) throw new Error(`af abort timed out for run ${runId}`);
    if (res.code !== 0 && res.code !== 4) {
      throw new Error(`af abort failed with code ${res.code}: ${res.stderr || res.stdout}`);
    }
    return res.code === 0;
  };

  const closeRun = async (runId: string, session: Session): Promise<void> => {
    const cwd = resolveProjectCwd(runId, session);
    const res = await afInvoker({
      argv: ["reconcile", "--run", runId, "--end-workers"],
      cwd,
      kind: "write",
      human: true,
    });
    if (res.timedOut) throw new Error(`af reconcile --end-workers timed out for run ${runId}`);
    if (res.code === 4) {
      throw new ServiceError(
        409,
        "af_cleanup_pending",
        "Cannot archive while af cleanup is pending",
      );
    }
    if (res.code !== 0) {
      throw new Error(
        `af reconcile --end-workers failed with code ${res.code}: ${res.stderr || res.stdout}`,
      );
    }
  };

  const backing: AfLegacyGuardBacking = {
    sessionRun,
    runStatus,
    registeredWorktrees,
    isAfProject,
    inboxOrigin,
    afInboxIdsForFilter,
    abortRun,
    closeRun,
    workerIsHosted,
  };

  return createAfLegacyRouteGuard(backing);
}

async function resolveHostId(
  explicitHostId: string | (() => string | Promise<string | null>) | undefined,
  homeDir: string,
  invoke: AfInvokeFn,
): Promise<string | null> {
  if (explicitHostId) {
    return typeof explicitHostId === "function" ? explicitHostId() : explicitHostId;
  }
  const res = await invoke({ argv: ["host", "id"], cwd: homeDir, kind: "read", timeoutMs: 5000 });
  if (res.timedOut || res.code !== 0) {
    return null;
  }
  const trimmed = res.stdout.trim();
  if (
    !trimmed ||
    trimmed.startsWith("-") ||
    trimmed.startsWith("{") ||
    /[\s\0\p{Cc}]/u.test(trimmed)
  ) {
    return null;
  }
  return trimmed;
}

/**
 * Start the CodeDen server (§4.1). This is the only entry point; it imports nothing
 * platform-specific so a desktop shell can host it later (§17).
 */
export async function startServer(opts: StartServerOptions): Promise<RunningServer> {
  const flags = resolveAfdeskFlags(opts.afdeskFlags);
  const log = opts.log ?? (() => {});
  const paths = ensureHome(opts.dataDir);
  const database = openDatabase(paths.db, opts.migrationsDir);
  const store = new EventStore(database.db);
  const settings = new SettingsStore(paths.settings);
  if (settings.reset) reportFileReset(settings.reset, FILE_RESET_NOTICES.settings, { store, log });
  const startedAt = Date.now();
  let port = opts.port;
  let runner: RunnerClient | undefined;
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
      else browserBridge.onStream(stream);
    },
    onReady: (runnerId) => {
      services.checksLoop.onRunnerReady();
      void services.recovery.onRunnerReady(runnerId);
    },
    requestTimeoutFloorMs: opts.runnerRequestTimeoutFloorMs,
    log,
  });
  const runnerStatus = () => runners.status();
  const hub = new WsHub(store, database.db, runnerStatus, {
    flushMs: opts.realtimeFlushMs,
    updateStatus: () => services.updates.snapshot(),
    artifacts: { artifactForPath: (path) => services.artifacts.artifactForPath(path) },
    presentDomainEvents: (events) => {
      if (!projectionDb?.isInitialized()) return events;
      const projects = afProjectView(
        services.projects.list({ includeArchived: true }),
        projectionDb,
      );
      return events.map((event) => {
        if (
          event.type !== "session.created" &&
          event.type !== "session.updated" &&
          event.type !== "project.created" &&
          event.type !== "project.updated"
        )
          return event;
        const parsed = EventEnvelope.safeParse(event);
        if (!parsed.success) return event;
        const env = parsed.data;
        if (env.type === "session.created" || env.type === "session.updated") {
          return {
            ...event,
            payload: { ...env.payload, session: projects.publicSession(env.payload.session) },
          };
        }
        if (env.type === "project.created" || env.type === "project.updated") {
          return { ...event, payload: { project: projects.publicProject(env.payload.project) } };
        }
        return event;
      });
    },
  });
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

  const scopedInvoker = createAfInvoker({ home: paths.home });
  const afInvoker: AfInvokerLike = opts.afInvoker ?? scopedInvoker;
  const afInvokeFn: AfInvokeFn =
    typeof afInvoker === "function" ? afInvoker : (call) => afInvoker.af(call);

  let ownsProjectionDb = false;
  let projectionDb: ProjectionDb | null = null;
  if (opts.projectionDb) {
    projectionDb =
      typeof opts.projectionDb === "function" ? (opts.projectionDb() ?? null) : opts.projectionDb;
  } else if (existsSync(paths.home)) {
    try {
      projectionDb = new ProjectionDb(projectionDbPath(paths.home));
      ownsProjectionDb = true;
    } catch (err) {
      log(`Failed to open projection db: ${err instanceof Error ? err.message : String(err)}`);
      projectionDb = null;
    }
  }

  let projector: Projector | undefined;
  if (projectionDb) {
    const activeProjection = projectionDb;
    let lastSnapshotJson: string | undefined;
    projector = new Projector({
      db: projectionDb,
      invoke: (call) => afInvokeFn(call),
      cwd: paths.home,
      onSnapshot: (snapshot) => {
        const json = JSON.stringify(snapshot);
        if (json !== lastSnapshotJson) {
          saveAfProjectLinks(activeProjection);
          lastSnapshotJson = json;
          hub.broadcastResync("projection_updated");
        }
      },
      onError: (err) => {
        log(`Projector error: ${err instanceof Error ? err.message : String(err)}`);
      },
    });
  }

  const afGuard =
    opts.afLegacyGuard ??
    (projectionDb
      ? createLiveAfLegacyGuard(projectionDb, afInvokeFn, paths.home, async (session) => {
          const runner = runners.forSession(session.id);
          if (!runner.isConnected()) return false;
          try {
            const status = await runner.request({ name: "runner.status" });
            return status.sessions.some(
              (worker) => worker.sessionId === session.id && worker.state !== "closing",
            );
          } catch {
            return false;
          }
        })
      : DEFAULT_AF_LEGACY_GUARD);

  let instanceResolvedHostId: string | null | undefined;
  const hostId =
    opts.hostId ??
    (async () => {
      if (instanceResolvedHostId) return instanceResolvedHostId;
      const resolved = await resolveHostId(undefined, paths.home, afInvokeFn);
      if (resolved) {
        instanceResolvedHostId = resolved;
      }
      return resolved ?? "";
    });
  const testMode = opts.testMode ?? process.env.AFDESK_TEST === "1";

  let resolvedMachineStateRoot: string | undefined =
    process.env.AGENT_FLOW_STATE_ROOT?.trim() || undefined;
  void scopedInvoker.resolveStateRoot().then(
    (root) => {
      resolvedMachineStateRoot = root;
    },
    (err) => {
      log(
        `Failed to resolve machine state root: ${err instanceof Error ? err.message : String(err)}`,
      );
    },
  );

  const services = createServices({
    db: database.db,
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
    afLegacyGuard: afGuard,
    projectionDb: projectionDb ?? undefined,
    afInvoker,
    log,
  });
  function saveAfProjectLinks(db: ProjectionDb) {
    afProjectView(services.projects.list({ includeArchived: true }), db).saveLinks();
  }

  if (projectionDb) saveAfProjectLinks(projectionDb);
  void projector?.start();
  // Find out early whether `generate_image` can be offered to agents.
  void services.images.refresh();
  services.lifecycle.start();
  services.orchestration.start();
  services.github.start({ sync: opts.github?.sync ?? process.env.CODEDEN_GITHUB_SYNC !== "0" });
  // A folder may have gained a git checkout or a GitHub remote while CodeDen was away.
  services.redetector.start();
  services.usage.start();
  if (isAfdeskFeatureEnabled(flags, "automations")) services.automations.start();
  if (isAfdeskFeatureEnabled(flags, "factory")) services.factory.start();
  services.worktreeCleanup.start();
  services.unwatchedApprovals.start();
  // Also shows the images of tool calls stored while the server stopped mid-copy.
  void services.generatedImages.start();
  services.prFeedback.start();
  services.autoRetry.start();
  services.checksLoop.start();
  // Settles failed runs whose work moved on, including those left from before a restart.
  services.inboxSettler.start();
  const stopUpdateEvents = services.updates.onChange((status) => hub.broadcastUpdate(status));
  if (isAfdeskFeatureEnabled(flags, "selfUpdate")) services.updates.start();

  let baseOrigins = new Set<string>();
  const app = new Hono();
  const wss = new WebSocketServer({ noServer: true });
  // The HTTP server never listens itself: `HttpListener` hands it connections, so network
  // access can move between 127.0.0.1 and 0.0.0.0 without touching open connections.
  const httpServer = createAdaptorServer({ fetch: app.fetch, websocket: { server: wss } });
  const listener = new HttpListener(
    httpServer as import("node:http").Server,
    isAfdeskFeatureEnabled(flags, "remoteAccess"),
  );
  const network = new NetworkAccess({
    store: new RemoteAccessStore(paths.remoteAccess, Date.now, (reset) =>
      reportFileReset(reset, FILE_RESET_NOTICES.remoteAccess, { store, log }),
    ),
    listener,
    interfaces: opts.networkInterfaces,
    securityLogFile: paths.remoteAccessLog,
    enabled: isAfdeskFeatureEnabled(flags, "remoteAccess"),
    log,
  });
  const sessionCookie = () => `codeden_session_${port}`;
  const tokenCookie = () => `codeden_token_${port}`;
  const allowedOrigins = () => {
    const own = [...network.ownHosts()].map((h) => `http://${h}:${port}`);
    return own.length === 0 ? baseOrigins : new Set([...baseOrigins, ...own]);
  };
  // First, so the "locked" and "forbidden" answers carry the policy too.
  app.use("*", contentSecurityPolicy());
  app.use(
    "*",
    securityMiddleware({
      token: opts.token,
      cookieName: tokenCookie,
      allowedOrigins,
      // `/mcp` authenticates agents with per-session tokens instead of the install token.
      publicPaths: new Set(["/api/health", "/mcp"]),
      // Agents and the desktop app only: never reachable from another device.
      loopbackOnlyPaths: new Set(["/mcp", ...BROWSER_LOOPBACK_ONLY_PATHS]),
      remote: {
        enabled: () => network.enabled,
        ownHosts: () => network.ownHosts(),
        port: () => port,
        sessionCookieName: sessionCookie,
        verifySession: (token) => network.store.verifySession(token),
      },
    }),
  );
  const api = createApi({
    services,
    runnerStatus,
    startedAt,
    network: { network, sessionCookie, tokenCookie, token: opts.token },
    log,
    shutdown: ({ stopRunner }) => {
      setTimeout(() => {
        void close({ stopRunner }).then(() => opts.onShutdownRequest?.());
      }, 50);
    },
    afGuard,
    projectionDb: projectionDb ?? undefined,
    afInvoker,
    hostId,
    getMachineStateRoot: () =>
      resolvedMachineStateRoot ?? process.env.AGENT_FLOW_STATE_ROOT ?? null,
    onAfterOp: (_op) => {
      void projector?.refresh();
    },
    testMode,
  });
  app.route("/api", api);
  const mcp = createMcpHandler({ tokens: services.mcpTokens, registry: services.tools, log });
  app.all("/mcp", (c) => mcp(c.req.raw));
  app.get(
    "/ws",
    upgradeWebSocket(() => hub.handlers()),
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
  app.get("/ws/pty", async (c, next) => {
    const query = TerminalQuery.safeParse(c.req.query());
    if (!query.success)
      return c.json({ error: { code: "bad_request", message: "Invalid terminal query" } }, 400);
    if (!query.data.ptyId) {
      const explicitCwd = c.req.query("cwd");
      const session = query.data.sessionId
        ? services.sessionRepo.find(query.data.sessionId)?.session
        : undefined;
      const candidateCwds = [
        ...(explicitCwd ? [explicitCwd] : []),
        ...(session?.worktreePath ? [session.worktreePath] : []),
        ...(session ? [session.cwd] : !explicitCwd ? [paths.home] : []),
      ];
      try {
        for (const candidate of candidateCwds) afGuard.assertTerminalOpenAllowed(candidate);
      } catch (error) {
        if (error instanceof ServiceError) {
          return c.json({ error: { code: error.code, message: error.message } }, error.status);
        }
        throw error;
      }
    }
    return upgradeWebSocket(() => terminals.handlers(query.data))(c, next);
  });
  const browserBridge = mountBrowserSockets(app, services, log);
  mountWeb(app, findWebDir(opts.webDir));

  if (network.store.enabled && !network.store.passwordSet) {
    log("network access is on but no password is set: listening on 127.0.0.1 only");
  }
  port = await listener.listen(opts.port, network.desiredHost());
  baseOrigins = new Set([...loopbackOrigins(port), ...(opts.allowedOrigins ?? [])]);
  const url = `http://127.0.0.1:${port}`;
  const lock: ServerLock = {
    pid: process.pid,
    port,
    version: CODEDEN_VERSION,
    startedAt: new Date(startedAt).toISOString(),
  };
  writeJsonFile(paths.serverLock, lock);
  log(`server listening on ${url}`);
  // Index transcript items the search index hasn't seen yet, a batch at a time (§6).
  const searchBackfill = new SearchBackfill(database.db, { log });
  searchBackfill.start();
  if (network.enabled) {
    log(
      `network access on: ${network
        .addresses()
        .map((a) => `${a.label} ${a.url}`)
        .join(", ")}`,
    );
  }

  if (opts.checkSetupOnStart !== false) {
    // Re-check tools silently on every launch (§14 step 6); results are cached.
    services.setup
      .status({ refresh: true })
      .catch((error: unknown) => log(`setup: ${String(error)}`));
  }

  if (opts.runner !== false) {
    const args = [
      ...(opts.enableFakeProvider ? ["--fake"] : []),
      ...(builtin ? [] : ["--no-builtin"]),
      ...(opts.openCodeExecutable ? ["--opencode", opts.openCodeExecutable] : []),
    ];
    const launch = opts.runner ?? defaultRunnerLaunch(args) ?? null;
    runner = runners.add({
      id: HOME_RUNNER_ID,
      backend: "local",
      home: true,
      dir: paths.home,
      lockFile: paths.runnerLock,
      launch,
      startTimeouts: opts.runnerStartTimeouts,
    });
    const started = runner.start();
    if (opts.waitForRunner) await started;
    else started.catch((error: unknown) => log(`runner: ${String(error)}`));
  }

  // Sessions in containers from before this start continue there, through new links.
  if (isAfdeskFeatureEnabled(flags, "dockerBackend")) void sandboxes.reattach();

  async function close(closeOpts: { stopRunner?: boolean } = {}): Promise<void> {
    closing ??= (async () => {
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
      services.updates.stop();
      await searchBackfill.stop();
      await services.localStt.stop();
      await redetectorStopped;
      stopUpdateEvents();
      stopTerminalEvents();
      await runners.close({ stopHome: closeOpts.stopRunner });
      hub.close();
      wss.close();
      await listener.close();
      if ("closeAllConnections" in httpServer) httpServer.closeAllConnections();
      if (projector) {
        projector.stop();
      }
      if (ownsProjectionDb && projectionDb) {
        projectionDb.close();
      }
      database.close();
      rmSync(paths.serverLock, { force: true });
    })();
    return closing;
  }

  const getProjectionSnapshot = (): AfBoardAllSnapshot | null => {
    if (!projectionDb) return null;
    const dump = projectionDb.dumpSnapshot();
    const globalMetaRaw = projectionDb.getMeta("global_json");
    let global: AfBoardAllSnapshot["global"];
    if (globalMetaRaw) {
      try {
        global = JSON.parse(globalMetaRaw);
      } catch (err) {
        log(`Failed to parse global_json: ${err instanceof Error ? err.message : String(err)}`);
      }
    }
    const selfRaw = projectionDb.getMeta("self_json");
    let self: AfBoardAllSnapshot["self"];
    if (selfRaw) {
      try {
        self = JSON.parse(selfRaw);
      } catch (err) {
        log(`Failed to parse self_json: ${err instanceof Error ? err.message : String(err)}`);
      }
    }
    const projects: AfBoardProjectEntry[] = dump.projects.map((p) => {
      const boardMeta = projectionDb.getBoardMeta(p.id);
      const runs = dump.runs.filter((r) => r.project === p.id).map((r) => r.row);
      const cards = dump.cards.filter((c) => c.project === p.id);
      return {
        id: p.id,
        path: p.path,
        kit: p.kit,
        board: {
          runs,
          cards,
          requests: boardMeta?.requests ?? [],
          prs: boardMeta?.prs ?? [],
          scope: boardMeta?.scope ?? undefined,
          control: boardMeta?.control ?? undefined,
          project: boardMeta?.project ?? undefined,
          roles: boardMeta?.roles ?? [],
          capacity: boardMeta?.capacity ?? undefined,
        },
      };
    });
    return {
      schema: "af-board/1",
      projects,
      global,
      self,
      state_root: projectionDb.getMeta("state_root") ?? undefined,
    };
  };

  return {
    port,
    url,
    launchUrl: `${url}/?token=${opts.token}`,
    paths,
    store,
    database,
    services,
    runner,
    runners,
    network,
    projectionDb,
    afInvoker,
    afGuard,
    projector,
    broadcastResync: (
      reason?: "gap" | "too_far_behind" | "server_restarted" | "projection_updated",
    ) => hub.broadcastResync(reason),
    getProjectionSnapshot,
    close,
  };
}

/** Type of the HTTP API for the Hono RPC client (`hc<AppType>(baseUrl + "/api")`). */
export type AppType = ReturnType<typeof createApi>;

/** The user's git name and email on this machine, for commits made in sandboxes. */
async function gitIdentity(exec: Exec): Promise<{ name: string | null; email: string | null }> {
  const read = async (key: string) => {
    const result = await exec("git", ["config", "--get", key], { timeoutMs: 5_000 });
    return result.code === 0 ? result.stdout.trim() || null : null;
  };
  return { name: await read("user.name"), email: await read("user.email") };
}
