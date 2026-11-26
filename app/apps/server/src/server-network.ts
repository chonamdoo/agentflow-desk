import type { Server } from "node:http";
import { HOME_RUNNER_ID } from "@codeden/contracts";
import { createAdaptorServer } from "@hono/node-server";
import { Hono } from "hono";
import { WebSocketServer } from "ws";
import { type AfdeskFlags, isAfdeskFeatureEnabled } from "./afdesk-flags";
import { contentSecurityPolicy } from "./content-security";
import type { EventStore } from "./events/store";
import { NetworkAccess } from "./network/access";
import { HttpListener } from "./network/listener";
import { SSH_ATTACH_COOKIE_NAME, SshAttachManager } from "./network/ssh-attach";
import { RemoteAccessStore } from "./network/store";
import { TailscaleMobileManager } from "./network/tailscale-mobile";
import type { HomePaths } from "./paths";
import { BROWSER_LOOPBACK_ONLY_PATHS } from "./realtime/browser-routes";
import type { RunnerClient } from "./runner/client";
import type { RunnerHub } from "./runner/hub";
import { defaultRunnerLaunch } from "./runner/launcher";
import { formatHostPort, matchesBearerBoundHost, securityMiddleware } from "./security";
import type { StartServerOptions } from "./server-types";
import type { Exec } from "./services/exec";
import { FILE_RESET_NOTICES, reportFileReset } from "./services/file-reset-notice";
import { generateToken } from "./token";

export function createServerHttpHost(opts: {
  serverOpts: StartServerOptions;
  flags: Readonly<AfdeskFlags>;
  paths: HomePaths;
  store: EventStore;
  instanceId?: string;
  log: (message: string) => void;
  getPort: () => number;
  getBaseOrigins: () => Set<string>;
  getHostId?: () => Promise<string> | string;
  onCloseSessionWs?: (sessionId: string) => void;
  onCloseAllMobileWs?: () => void;
}) {
  const { serverOpts, flags, paths, store, log, getPort, getBaseOrigins } = opts;
  const instanceId = opts.instanceId ?? generateToken(16);
  const app = new Hono();
  const wss = new WebSocketServer({ noServer: true });
  const httpServer = createAdaptorServer({ fetch: app.fetch, websocket: { server: wss } });
  const listener = new HttpListener(
    httpServer as Server,
    isAfdeskFeatureEnabled(flags, "remoteAccess"),
    "local",
  );
  const remoteStore = new RemoteAccessStore(paths.remoteAccess, Date.now, (reset) =>
    reportFileReset(reset, FILE_RESET_NOTICES.remoteAccess, { store, log }),
  );
  const network = new NetworkAccess({
    store: remoteStore,
    listener,
    interfaces: serverOpts.networkInterfaces,
    securityLogFile: paths.remoteAccessLog,
    enabled: isAfdeskFeatureEnabled(flags, "remoteAccess"),
    log,
  });
  const tailscale = new TailscaleMobileManager({
    httpServer: httpServer as Server,
    store: remoteStore,
    featureEnabled: isAfdeskFeatureEnabled(flags, "tailscaleMobile"),
    getHostId: opts.getHostId ?? (() => ""),
    pendingCleanupFile: paths.tailscalePendingCleanup,
    desiredStateFile: paths.tailscaleServeDesired,
    adapterOptions: serverOpts.tailscaleMobile?.adapter,
    now: serverOpts.tailscaleMobile?.now,
    onRecordSecurityEvent: (address, reason) => network.recordFailedSignIn(address, reason),
    onCloseSessionWs: opts.onCloseSessionWs,
    onCloseAllMobileWs: opts.onCloseAllMobileWs,
    log,
  });
  const sshAttach = new SshAttachManager({
    httpServer: httpServer as Server,
    store: remoteStore,
    featureEnabled: isAfdeskFeatureEnabled(flags, "headlessHost"),
    instanceId,
    now: serverOpts.sshAttach?.now,
    onRecordSecurityEvent: (address, reason) => network.recordFailedSignIn(address, reason),
    onCloseSessionWs: opts.onCloseSessionWs,
    onCloseAllAttachWs: opts.onCloseAllMobileWs,
    log,
  });
  const sessionCookie = () => `codeden_session_${getPort()}`;
  const tokenCookie = () => `codeden_token_${getPort()}`;
  const allowedOrigins = () => {
    const own = [...network.ownHosts()].map((h) => `http://${formatHostPort(h, getPort())}`);
    return own.length === 0 ? getBaseOrigins() : new Set([...getBaseOrigins(), ...own]);
  };
  app.use("*", contentSecurityPolicy());
  app.use(
    "*",
    securityMiddleware({
      token: serverOpts.token,
      cookieName: tokenCookie,
      allowedOrigins,
      publicPaths: new Set(["/api/health", "/mcp", "/.well-known/afdesk/environment"]),
      loopbackOnlyPaths: new Set(["/mcp", "/runner", ...BROWSER_LOOPBACK_ONLY_PATHS]),
      remote: {
        enabled: () => network.enabled,
        ownHosts: () => network.ownHosts(),
        port: getPort,
        sessionCookieName: sessionCookie,
        verifySession: (token) => {
          const session = network.store.verifySession(token);
          return session && session.scope === undefined ? session : undefined;
        },
        verifyBearerSession: (token, host) => {
          if (!token) return undefined;
          const session = network.store.verifySession(token);
          if (!session?.scope || session.scope === "desktop:attach" || !session.boundHost) {
            return undefined;
          }
          if (!matchesBearerBoundHost(session.boundHost, host)) {
            return undefined;
          }
          return {
            id: session.id,
            scope: session.scope,
            boundHost: session.boundHost,
          };
        },
        consumeWsTicket: (ticket, host, scheme) =>
          tailscale.consumeWsTicket(ticket, host, { requireEnabled: false, scheme }),
      },
      tailscale: {
        enabled: () => tailscale.enabled,
        probing: () => tailscale.probing,
        expectedHost: () => tailscale.expectedHost(),
        expectedOrigin: () => tailscale.expectedOrigin(),
        verifyBearerSession: (token, host) => tailscale.verifyBearerSession(token, host),
        consumeWsTicket: (ticket, host) => tailscale.consumeWsTicket(ticket, host),
      },
      sshAttach: {
        enabled: () => sshAttach.enabled,
        cookieName: () => SSH_ATTACH_COOKIE_NAME,
        verifyCookieSession: (token) => sshAttach.verifyCookieSession(token),
      },
    }),
  );
  return {
    app,
    wss,
    httpServer,
    listener,
    network,
    tailscale,
    sshAttach,
    sessionCookie,
    tokenCookie,
  };
}

export async function startHomeRunner(opts: {
  serverOpts: StartServerOptions;
  builtin: boolean;
  paths: HomePaths;
  runners: RunnerHub;
  log: (message: string) => void;
}): Promise<RunnerClient | undefined> {
  const { serverOpts, builtin, paths, runners, log } = opts;
  if (serverOpts.runner === false) return undefined;
  const args = [
    ...(serverOpts.enableFakeProvider ? ["--fake"] : []),
    ...(builtin ? [] : ["--no-builtin"]),
    ...(serverOpts.openCodeExecutable ? ["--opencode", serverOpts.openCodeExecutable] : []),
  ];
  const launch = serverOpts.runner ?? defaultRunnerLaunch(args) ?? null;
  const runner = runners.add({
    id: HOME_RUNNER_ID,
    backend: "local",
    home: true,
    dir: paths.home,
    lockFile: paths.runnerLock,
    launch,
    startTimeouts: serverOpts.runnerStartTimeouts,
  });
  const started = runner.start();
  if (serverOpts.waitForRunner) await started;
  else started.catch((error: unknown) => log(`runner: ${String(error)}`));
  return runner;
}

/** The user's git name and email on this machine, for commits made in sandboxes. */
export async function gitIdentity(
  exec: Exec,
): Promise<{ name: string | null; email: string | null }> {
  const read = async (key: string) => {
    const result = await exec("git", ["config", "--get", key], { timeoutMs: 5_000 });
    return result.code === 0 ? result.stdout.trim() || null : null;
  };
  return { name: await read("user.name"), email: await read("user.email") };
}
