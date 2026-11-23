import { rmSync } from "node:fs";
import { CODEDEN_VERSION, HOME_RUNNER_ID, type ServerLock } from "@codeden/contracts";
import { ImageEngineRegistry } from "@codeden/providers";
import { createAdaptorServer, upgradeWebSocket } from "@hono/node-server";
import { Hono } from "hono";
import { WebSocketServer } from "ws";
import { presentAfDomainEvents } from "./af/realtime";
import { wireAfServer } from "./af/server-wiring";
import { isAfdeskFeatureEnabled, resolveAfdeskFlags } from "./afdesk-flags";
import { contentSecurityPolicy } from "./content-security";
import { openDatabase } from "./db/client";
import { EventStore } from "./events/store";
import { DockerBackend } from "./execution/docker/backend";
import { SandboxService } from "./execution/sandboxes";
import { writeJsonFile } from "./json-file";
import { createMcpHandler } from "./mcp/endpoint";
import { NetworkAccess } from "./network/access";
import { HttpListener } from "./network/listener";
import { RemoteAccessStore } from "./network/store";
import { ensureHome } from "./paths";
import { BROWSER_LOOPBACK_ONLY_PATHS, mountBrowserSockets } from "./realtime/browser-routes";
import { WsHub } from "./realtime/hub";
import { mountTerminalSocket } from "./realtime/terminal-routes";
import { TerminalBridge } from "./realtime/terminals";
import { createApi } from "./routes/api";
import { findWebDir, mountWeb } from "./routes/static";
import type { RunnerClient } from "./runner/client";
import { RunnerHub } from "./runner/hub";
import { defaultRunnerLaunch } from "./runner/launcher";
import { loopbackOrigins, securityMiddleware } from "./security";
import type { RunningServer, StartServerOptions } from "./server-types";
import { createServices } from "./services/container";
import { type Exec, runTool } from "./services/exec";
import { FILE_RESET_NOTICES, reportFileReset } from "./services/file-reset-notice";
import { afProjectView } from "./services/projects/af-projects";
import { runnerHasLiveAfWorker } from "./services/runner-port";
import { SearchBackfill } from "./services/search/backfill";
import { createSecretStore, MemorySecretStore } from "./services/secrets";
import { sessionWorkdir } from "./services/sessions/workdir";
import { SettingsStore } from "./settings-store";

export { createLiveAfLegacyGuard } from "./af/live-legacy-guard";
export type { RunningServer, StartServerOptions } from "./server-types";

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
    onHomeProcessEvent: (event, ts) => {
      services.afRuntime?.attachLoop.handleProcessEvent(event, Date.parse(ts));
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
    presentDomainEvents: (events) =>
      presentAfDomainEvents(
        events,
        af.projectionStatus() === "ready" ? projectionDb : null,
        services,
      ),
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

  const af = wireAfServer(opts, paths.home, {
    log,
    detectRegisteredProjectGit: (path) => services.projects.detectRegisteredProjectGit(path),
    projectView: (projection) =>
      afProjectView(
        services.projects.list({ includeArchived: true }),
        projection,
        database.db,
        store,
      ),
    onProjectionUpdated: () => hub.broadcastResync("projection_updated"),
    workerIsActive: (session) => runnerHasLiveAfWorker(runners.forSession(session.id), session.id),
    getAttachLoop: () => services.afRuntime?.attachLoop,
  });
  const { afInvoker, projectionDb, projector, afGuard } = af;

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
  const afStarted = af.start();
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
    inboxState: af.inboxState,
    afInvoker,
    hostId: af.hostId,
    getMachineStateRoot: af.getMachineStateRoot,
    projectionStatus: af.projectionStatus,
    refreshProjectDisplay: af.refreshProjectDisplay,
    prepareProjectGit: af.prepareProjectGit,
    getContainment: af.getContainment,
    getDoctorScope: af.getDoctorScope,
    onAfterOp: () => {
      void projector?.refresh();
    },
    testMode: af.testMode,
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
  mountTerminalSocket(app, terminals, services, afGuard);
  const browserBridge = mountBrowserSockets(app, services, log);
  mountWeb(app, findWebDir(opts.webDir));

  if (network.store.enabled && !network.store.passwordSet) {
    log("network access is on but no password is set: listening on 127.0.0.1 only");
  }
  await af.prepareHost();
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

  void services.afRuntime?.start(afStarted);

  // Sessions in containers from before this start continue there, through new links.
  if (isAfdeskFeatureEnabled(flags, "dockerBackend")) void sandboxes.reattach();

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
      services.updates.stop();
      await searchBackfill.stop();
      await services.localStt.stop();
      await redetectorStopped;
      stopUpdateEvents();
      stopTerminalEvents();
      await runners.close({ stopHome: closeOpts.stopRunner });
      await afStopped;
      hub.close();
      wss.close();
      await listener.close();
      if ("closeAllConnections" in httpServer) httpServer.closeAllConnections();
      af.close();
      database.close();
      rmSync(paths.serverLock, { force: true });
    })();
    return closing;
  }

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
    getProjectionSnapshot: af.getProjectionSnapshot,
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
