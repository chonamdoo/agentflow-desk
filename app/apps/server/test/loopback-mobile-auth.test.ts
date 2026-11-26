import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { resolveAfdeskFlags } from "../src/afdesk-flags";
import { createBotPlatformWiring } from "../src/bots/p45-wiring/adapters";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { ensureHome } from "../src/paths";
import { PushDispatcher } from "../src/push/push-dispatcher";
import { PushTokenStore } from "../src/push/push-store";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { resolveBotRouteActor } from "../src/routes/api";
import { createBotsRoutes } from "../src/routes/bots";
import { mobileRoutes } from "../src/routes/mobile";
import { errorResponse } from "../src/routes/validate";
import { loopbackOrigins, matchesBearerBoundHost } from "../src/security";
import { createServerHttpHost } from "../src/server-network";
import { runnerPort, singleRunner } from "../src/services/runner-port";

const INSTALL_TOKEN = "a".repeat(64);
const LAN_IP = "192.168.1.42";
const REMOTE_PEER = "192.168.1.88";
const HOST_ID = "01900000-0000-7000-8000-000000000555";

const tempDirs: string[] = [];
const cleanups: Array<() => Promise<void> | void> = [];

afterEach(async () => {
  while (cleanups.length > 0) {
    await cleanups.pop()?.();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

async function setupServerHost(opts: { remoteAccess?: boolean } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-loopback-mobile-"));
  tempDirs.push(dir);
  const paths = ensureHome(dir);
  const database = openDatabase(paths.db);
  const store = new EventStore(database.db);
  const flags = resolveAfdeskFlags({
    remoteAccess: opts.remoteAccess ?? false,
    tailscaleMobile: false,
  });
  let boundPort = 0;

  const host = createServerHttpHost({
    serverOpts: {
      port: 0,
      dataDir: dir,
      token: INSTALL_TOKEN,
      networkInterfaces: () => ({
        en0: [
          {
            address: LAN_IP,
            family: "IPv4",
            internal: false,
            netmask: "255.255.255.0",
            mac: "00:00:00:00:00:00",
            cidr: `${LAN_IP}/24`,
          },
        ],
      }),
    },
    flags,
    paths,
    store,
    log: () => {},
    getPort: () => boundPort,
    getBaseOrigins: () => new Set(loopbackOrigins(boundPort)),
    getHostId: () => HOST_ID,
  });

  const pushStore = new PushTokenStore(database.client);
  const push = new PushDispatcher({
    db: database.client,
    store: pushStore,
    senders: [],
    liveDeviceIds: () => new Set(),
  });
  const botPlatform = createBotPlatformWiring({
    db: database.client,
    homeDir: dir,
    afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
    resolveRepoPath: () => dir,
    runners: singleRunner(runnerPort(() => undefined)),
  });
  const broadcaster = createBotRealtimeBroadcaster({
    hub: { broadcastBotEvent: () => {} },
  });

  host.app.get("/.well-known/afdesk/environment", async (c) =>
    c.json(await host.tailscale.environmentInfo()),
  );
  host.app.all("/mcp", (c) => c.json({ mcp: true }));

  const api = new Hono()
    .onError((err, c) => errorResponse(err, c))
    .get("/health", (c) => c.json({ ok: true }))
    .route("/mobile", mobileRoutes({ network: host.network, pushStore, push }))
    .route(
      "/bots",
      createBotsRoutes({
        db: database.client,
        botPlatform,
        broadcaster,
        resolveActor: resolveBotRouteActor,
      }),
    )
    .get("/af/state", (c) => c.json({ ok: true, actor: resolveBotRouteActor(c) }))
    .post("/af/hold-global", (c) => c.json({ held: true }))
    .post("/af/project-add", (c) => c.json({ added: true }))
    .get("/secrets", (c) => c.json({ secret: "forbidden" }))
    .get("/network", (c) => c.json({ network: true }))
    .post("/shutdown", (c) => c.json({ shuttingDown: true }))
    .get("/files", (c) => c.json({ files: [] }))
    .get("/browser/state", (c) => c.json({ open: false }));

  host.app.route("/api", api);

  boundPort = await host.listener.listen(0, "127.0.0.1");
  cleanups.push(async () => {
    await host.tailscale.close();
    await host.listener.close();
    host.wss.close();
    database.close();
  });

  const send = (
    path: string,
    reqOpts: {
      method?: string;
      peer?: string;
      host?: string;
      headers?: Record<string, string>;
      body?: unknown;
    } = {},
  ) => {
    const reqHost = reqOpts.host ?? `127.0.0.1:${boundPort}`;
    const headers = new Headers(reqOpts.headers);
    if (!headers.has("host")) headers.set("host", reqHost);
    let body: string | undefined;
    if (reqOpts.body !== undefined) {
      body = JSON.stringify(reqOpts.body);
      if (!headers.has("content-type")) headers.set("content-type", "application/json");
    }
    return Promise.resolve(
      host.app.fetch(
        new Request(`http://${reqHost}${path}`, {
          method: reqOpts.method ?? "GET",
          headers,
          body,
        }),
        { incoming: { socket: { remoteAddress: reqOpts.peer ?? "127.0.0.1" } } },
      ),
    );
  };

  return { host, port: boundPort, send };
}

describe("matchesBearerBoundHost", () => {
  it("matches exact hosts and loopback aliases on the same port, rejecting mismatches", () => {
    expect(matchesBearerBoundHost("127.0.0.1:4317", "127.0.0.1:4317")).toBe(true);
    expect(matchesBearerBoundHost("127.0.0.1:4317", "10.0.2.2:4317")).toBe(true);
    expect(matchesBearerBoundHost("127.0.0.1:4317", "localhost:4317")).toBe(true);
    expect(matchesBearerBoundHost("127.0.0.1:4317", "[::1]:4317")).toBe(true);
    expect(matchesBearerBoundHost("10.0.2.2:4317", "127.0.0.1:4317")).toBe(true);
    expect(matchesBearerBoundHost("box.tail.ts.net", "box.tail.ts.net")).toBe(true);

    expect(matchesBearerBoundHost("127.0.0.1:4317", "10.0.2.2:9999")).toBe(false);
    expect(matchesBearerBoundHost("127.0.0.1:4317", "10.0.2.2")).toBe(false);
    expect(matchesBearerBoundHost("192.168.1.42:4317", "127.0.0.1:4317")).toBe(false);
    expect(matchesBearerBoundHost("box.tail.ts.net", "127.0.0.1:4317")).toBe(false);
    expect(matchesBearerBoundHost("100.64.0.10:4317", "192.168.1.42:4317")).toBe(false);
    expect(matchesBearerBoundHost("", "127.0.0.1:4317")).toBe(false);
  });
});

describe("Server loopback mobile connection fixes", () => {
  it("serves /.well-known/afdesk/environment on loopback without auth while keeping Host and proxy-header checks", async () => {
    const { port, send } = await setupServerHost();

    const localEnv = await send("/.well-known/afdesk/environment");
    expect(localEnv.status).toBe(200);
    expect(await localEnv.json()).toMatchObject({
      schema: 1,
      environmentId: HOST_ID,
    });

    const emulatorEnv = await send("/.well-known/afdesk/environment", {
      host: `10.0.2.2:${port}`,
    });
    expect(emulatorEnv.status).toBe(200);
    expect(await emulatorEnv.json()).toMatchObject({
      schema: 1,
      environmentId: HOST_ID,
    });

    const badHost = await send("/.well-known/afdesk/environment", {
      host: `evil.example:${port}`,
    });
    expect(badHost.status).toBe(403);
    expect(await badHost.text()).toBe("Forbidden host");

    const forgedProxy = await send("/.well-known/afdesk/environment", {
      headers: { "x-forwarded-for": "100.64.0.9" },
    });
    expect(forgedProxy.status).toBe(403);
    expect(await forgedProxy.text()).toBe("Forbidden proxy header");
  });

  it("allows Android Emulator alias 10.0.2.2 only on loopback sockets and blocks remote spoofed loopback hosts", async () => {
    const { host, port, send } = await setupServerHost({ remoteAccess: true });

    for (const peer of ["127.0.0.1", "::1", "::ffff:127.0.0.1"]) {
      const ok = await send("/api/health", { peer, host: `10.0.2.2:${port}` });
      expect(ok.status, peer).toBe(200);
    }

    const wrongLocalAlias = await send("/api/health", { host: `10.0.2.3:${port}` });
    expect(wrongLocalAlias.status).toBe(403);
    expect(await wrongLocalAlias.text()).toBe("Forbidden host");

    const remoteWhileOff = await send("/api/health", {
      peer: REMOTE_PEER,
      host: `10.0.2.2:${port}`,
    });
    expect(remoteWhileOff.status).toBe(403);
    expect(await remoteWhileOff.text()).toBe("Network access is off");

    await host.network.setPassword({ password: "maple-river-quiet-orbit-candle" });
    await host.network.setEnabled(true);

    for (const spoofedHost of [`10.0.2.2:${port}`, `127.0.0.1:${port}`, `localhost:${port}`]) {
      const spoofed = await send("/api/health", {
        peer: REMOTE_PEER,
        host: spoofedHost,
      });
      expect(spoofed.status, spoofedHost).toBe(403);
      expect(await spoofed.text()).toBe("Forbidden host");
    }

    const legitimateLan = await send("/api/health", {
      peer: REMOTE_PEER,
      host: `${LAN_IP}:${port}`,
    });
    expect(legitimateLan.status).toBe(200);
  });

  it("authenticates paired Bearer cds_ mobile sessions on 127.0.0.1 and 10.0.2.2 loopback identically to remote mobile", async () => {
    const { host, port, send } = await setupServerHost();

    const standard = host.network.store.createSession({
      label: "iOS Simulator",
      address: "mobile-pair",
      scope: "mobile:standard",
      boundHost: `127.0.0.1:${port}`,
      ttlDays: 7,
    });
    const readonly = host.network.store.createSession({
      label: "Android Emulator RO",
      address: "mobile-pair",
      scope: "mobile:readonly",
      boundHost: `127.0.0.1:${port}`,
      ttlDays: 7,
    });

    for (const targetHost of [`127.0.0.1:${port}`, `10.0.2.2:${port}`, `localhost:${port}`]) {
      const auth = { authorization: `Bearer ${standard.token}` };

      const devices = await send("/api/mobile/devices", { host: targetHost, headers: auth });
      expect(devices.status, targetHost).toBe(200);
      const devicesBody = (await devices.json()) as {
        devices: Array<{ id: string; is_current: boolean; scope: string }>;
      };
      expect(devicesBody.devices.find((d) => d.id === standard.session.id)).toMatchObject({
        is_current: true,
        scope: "mobile:standard",
      });

      const bots = await send("/api/bots", { host: targetHost, headers: auth });
      expect(bots.status, targetHost).toBe(200);

      const afState = await send("/api/af/state", { host: targetHost, headers: auth });
      expect(afState.status, targetHost).toBe(200);
      expect(await afState.json()).toMatchObject({
        ok: true,
        actor: { kind: "mobile_owner", id: standard.session.id },
      });
    }

    const roAuth = { authorization: `Bearer ${readonly.token}` };
    const roDevices = await send("/api/mobile/devices", {
      host: `10.0.2.2:${port}`,
      headers: roAuth,
    });
    expect(roDevices.status).toBe(200);

    const roAfState = await send("/api/af/state", {
      host: `10.0.2.2:${port}`,
      headers: roAuth,
    });
    expect(roAfState.status).toBe(200);
    expect(await roAfState.json()).toMatchObject({
      ok: true,
      actor: { kind: "mobile_readonly", id: readonly.session.id },
    });

    const roPush = await send("/api/mobile/push-token", {
      method: "POST",
      host: `10.0.2.2:${port}`,
      headers: roAuth,
      body: { platform: "fcm", token: "fcm-emulator-token-0123456789" },
    });
    expect(roPush.status).toBe(200);

    const roBlockedMutation = await send("/api/af/hold-global", {
      method: "POST",
      host: `10.0.2.2:${port}`,
      headers: roAuth,
      body: { mode: "pause" },
    });
    expect(roBlockedMutation.status).toBe(403);
    expect(((await roBlockedMutation.json()) as { error: { code: string } }).error.code).toBe(
      "mobile_scope_denied",
    );

    const roSelfRevoke = await send("/api/mobile/devices/current", {
      method: "DELETE",
      host: `10.0.2.2:${port}`,
      headers: roAuth,
    });
    expect(roSelfRevoke.status).toBe(200);

    const afterSelfRevoke = await send("/api/mobile/devices", {
      host: `10.0.2.2:${port}`,
      headers: roAuth,
    });
    expect(afterSelfRevoke.status).toBe(401);
  });

  it("fails closed with 401 on invalid, expired, revoked, non-mobile, or host-mismatched cds_ tokens on loopback", async () => {
    const { host, port, send } = await setupServerHost();
    const installCookie = `${host.tokenCookie()}=${INSTALL_TOKEN}`;

    const expired = host.network.store.createSession({
      label: "Expired Mobile",
      address: "mobile-pair",
      scope: "mobile:standard",
      boundHost: `127.0.0.1:${port}`,
      ttlDays: -1,
    });
    const revoked = host.network.store.createSession({
      label: "Revoked Mobile",
      address: "mobile-pair",
      scope: "mobile:standard",
      boundHost: `127.0.0.1:${port}`,
      ttlDays: 7,
    });
    host.network.store.revoke(revoked.session.id);

    const tailscaleBound = host.network.store.createSession({
      label: "Tailscale Bound",
      address: "tailscale-serve",
      scope: "mobile:standard",
      boundHost: "box.tail.ts.net",
      ttlDays: 7,
    });
    const lanBound = host.network.store.createSession({
      label: "LAN Bound",
      address: "mobile-pair",
      scope: "mobile:standard",
      boundHost: `${LAN_IP}:${port}`,
      ttlDays: 7,
    });
    const wrongPort = host.network.store.createSession({
      label: "Wrong Port Loopback",
      address: "mobile-pair",
      scope: "mobile:standard",
      boundHost: `127.0.0.1:${port + 1}`,
      ttlDays: 7,
    });
    const webCookieSession = host.network.store.createSession({
      label: "Web Browser",
      address: REMOTE_PEER,
    });

    const badTokens: Array<[string, string]> = [
      ["unknown", "cds_not-a-valid-token"],
      ["expired", expired.token],
      ["revoked", revoked.token],
      ["tailscale-bound", tailscaleBound.token],
      ["lan-bound", lanBound.token],
      ["wrong-port", wrongPort.token],
      ["web-session-without-scope", webCookieSession.token],
    ];

    for (const [label, badToken] of badTokens) {
      const res = await send("/api/af/state", {
        host: `10.0.2.2:${port}`,
        headers: { authorization: `Bearer ${badToken}` },
      });
      expect(res.status, label).toBe(401);
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe("unauthorized");

      const withCookie = await send("/api/af/state", {
        host: `127.0.0.1:${port}`,
        headers: {
          authorization: `Bearer ${badToken}`,
          cookie: installCookie,
        },
      });
      expect(withCookie.status, `${label} + install cookie`).toBe(401);
    }
  });

  it("enforces desktop_owner_required and privileged local-only blocks for loopback mobile sessions", async () => {
    const { host, port, send } = await setupServerHost();
    const mobile = host.network.store.createSession({
      label: "iOS Simulator Owner",
      address: "mobile-pair",
      scope: "mobile:standard",
      boundHost: `127.0.0.1:${port}`,
      ttlDays: 7,
    });
    const mobileAuth = { authorization: `Bearer ${mobile.token}` };
    const desktopAuth = { authorization: `Bearer ${INSTALL_TOKEN}` };

    const botCreatePayload = {
      slug: "mobile-blocked-bot",
      displayName: "Mobile Blocked Bot",
      role: "ops",
    };

    const mobileCreateBot = await send("/api/bots", {
      method: "POST",
      host: `127.0.0.1:${port}`,
      headers: mobileAuth,
      body: botCreatePayload,
    });
    expect(mobileCreateBot.status).toBe(403);
    expect(((await mobileCreateBot.json()) as { error: { code: string } }).error.code).toBe(
      "desktop_owner_required",
    );

    const emuCreateBot = await send("/api/bots", {
      method: "POST",
      host: `10.0.2.2:${port}`,
      headers: mobileAuth,
      body: botCreatePayload,
    });
    expect(emuCreateBot.status).toBe(403);
    expect(((await emuCreateBot.json()) as { error: { code: string } }).error.code).toBe(
      "desktop_owner_required",
    );

    const desktopCreateBot = await send("/api/bots", {
      method: "POST",
      host: `127.0.0.1:${port}`,
      headers: desktopAuth,
      body: botCreatePayload,
    });
    expect(desktopCreateBot.status).toBe(201);

    const desktopMobileDevices = await send("/api/mobile/devices", {
      host: `127.0.0.1:${port}`,
      headers: desktopAuth,
    });
    expect(desktopMobileDevices.status).toBe(401);
    expect(((await desktopMobileDevices.json()) as { error: { code: string } }).error.code).toBe(
      "mobile_session_required",
    );

    for (const [method, path, body] of [
      ["GET", "/api/secrets", undefined],
      ["GET", "/api/network", undefined],
      ["POST", "/api/shutdown", {}],
      ["GET", "/api/files", undefined],
      ["POST", "/api/af/project-add", { path: "/tmp/repo" }],
    ] as const) {
      const denied = await send(path, {
        method,
        host: `10.0.2.2:${port}`,
        headers: mobileAuth,
        body,
      });
      expect(denied.status, `${method} ${path}`).toBe(403);
      expect(((await denied.json()) as { error: { code: string } }).error.code).toBe(
        "mobile_scope_denied",
      );
    }

    const browserDenied = await send("/api/browser/state", {
      host: `10.0.2.2:${port}`,
      headers: mobileAuth,
    });
    expect(browserDenied.status).toBe(404);
  });
});
