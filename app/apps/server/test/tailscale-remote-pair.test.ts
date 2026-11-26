import { createHash, generateKeyPairSync } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { resolveAfdeskFlags } from "../src/afdesk-flags";
import { createApprovalRequestRecord } from "../src/bots/core/bot-approvals-store";
import { createBotPlatformWiring } from "../src/bots/p45-wiring/adapters";
import { openDatabase } from "../src/db/client";
import { NetworkAccess } from "../src/network/access";
import { setSocketIngress } from "../src/network/ingress";
import type { BindHost, HttpListener } from "../src/network/listener";
import { RemoteAccessStore } from "../src/network/store";
import { TailscaleMobileManager } from "../src/network/tailscale-mobile";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { agUiRoutes } from "../src/routes/ag-ui";
import { resolveBotRouteActor } from "../src/routes/api";
import { createBotsRoutes } from "../src/routes/bots";
import { authRoutes, networkRoutes } from "../src/routes/network";
import { errorResponse } from "../src/routes/validate";
import { loopbackOrigins, securityMiddleware } from "../src/security";
import {
  buildMobilePairingUri,
  buildMobilePairPayload,
  buildMobileSseHeaders,
  DEFAULT_TAILSCALE_PROBE_TIMEOUT_MS,
  isAllowedTailscaleOrigin,
  isTailscaleCgnatIp,
  isTailscaleMagicDnsHost,
  MOBILE_AG_UI_STREAM_TEMPLATE,
  type MobilePairResponse,
  parseTailscaleProbeJson,
  probeTailscaleStatus,
  type TailscaleExecFileFn,
  type TailscaleProbeResult,
} from "../src/services/network/tailscale";
import { runnerPort, singleRunner } from "../src/services/runner-port";

const INSTALL_TOKEN = "a".repeat(64);
const PORT = 4317;
const LAN_IP = "192.168.1.42";
const TS_IP = "100.64.12.34";
const MAGIC_DNS = "desk-mac.tail99.ts.net";
const HOST_ID = "01900000-0000-7000-8000-000000000777";
const REMOTE_PEER = "192.168.1.88";

const tempDirs: string[] = [];
const activeManagers: TailscaleMobileManager[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "af-ts-remote-pair-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(async () => {
  while (activeManagers.length > 0) {
    await activeManagers.pop()?.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

class FakeListener {
  host: BindHost = "127.0.0.1";
  port = PORT;
  async rebind(host: BindHost) {
    this.host = host;
  }
  dropRemote() {
    return 0;
  }
}

function makeRunningTailscaleJson(overrides: Record<string, unknown> = {}): string {
  return JSON.stringify({
    BackendState: "Running",
    CurrentTailnet: {
      Name: "studio.ts.net",
      MagicDNSSuffix: "tail99.ts.net",
    },
    Self: {
      HostName: "desk-mac",
      DNSName: `${MAGIC_DNS}.`,
      Online: true,
      TailscaleIPs: [TS_IP, "fd7a:115c:a1e0::1"],
      CapMap: { https: [] },
    },
    Peer: {
      peer1: { HostName: "pixel-9", Online: true },
      peer2: { HostName: "iphone-16", Online: false },
    },
    ...overrides,
  });
}

function makeConnectedProbe(overrides: Partial<TailscaleProbeResult> = {}): TailscaleProbeResult {
  return {
    installed: true,
    connected: true,
    backendState: "Running",
    magicDnsName: MAGIC_DNS,
    tailscaleIpv4: TS_IP,
    tailscaleIps: [TS_IP],
    tailnetName: "studio.ts.net",
    selfHostName: "desk-mac",
    selfOnline: true,
    httpsServeEnabled: true,
    peerCount: 2,
    onlinePeerCount: 1,
    peersReachable: true,
    error: null,
    probedAt: "2026-11-26T00:00:00.000Z",
    ...overrides,
  };
}

function makeOfflineProbe(overrides: Partial<TailscaleProbeResult> = {}): TailscaleProbeResult {
  return {
    installed: false,
    connected: false,
    backendState: "NotInstalled",
    magicDnsName: null,
    tailscaleIpv4: null,
    tailscaleIps: [],
    tailnetName: null,
    selfHostName: null,
    selfOnline: false,
    httpsServeEnabled: false,
    peerCount: 0,
    onlinePeerCount: 0,
    peersReachable: false,
    error: { code: "tailscale_not_installed", message: "Tailscale CLI is not installed." },
    probedAt: "2026-11-26T00:00:00.000Z",
    ...overrides,
  };
}

function createRouteTestHarness(opts: {
  probe?: TailscaleProbeResult;
  withSecurityMiddleware?: boolean;
  includeLan?: boolean;
  withTailscaleServe?: boolean;
}) {
  const dir = createTempDir();
  const store = new RemoteAccessStore(join(dir, "remote-access.json"));
  const listener = new FakeListener();
  const network = new NetworkAccess({
    store,
    listener: listener as unknown as HttpListener,
    interfaces: () => ({
      ...(opts.includeLan !== false
        ? {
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
          }
        : {}),
    }),
    enabled: true,
  });

  let tailscale: TailscaleMobileManager | undefined;
  if (opts.withTailscaleServe) {
    const httpServer = createServer();
    let serveTargetPort: number | null = null;
    tailscale = new TailscaleMobileManager({
      httpServer,
      store,
      featureEnabled: true,
      getHostId: () => HOST_ID,
      adapterOptions: {
        runCommand: async (args) => {
          if (args[0] === "status" && args[1] === "--json") {
            return {
              code: 0,
              stdout: makeRunningTailscaleJson(),
              stderr: "",
              timedOut: false,
            };
          }
          if (args[0] === "serve" && args[1] === "status") {
            return {
              code: 0,
              stdout:
                serveTargetPort === null
                  ? "{}"
                  : JSON.stringify({
                      Web: {
                        [`${MAGIC_DNS}:443`]: {
                          Handlers: { "/": { Proxy: `http://127.0.0.1:${serveTargetPort}` } },
                        },
                      },
                    }),
              stderr: "",
              timedOut: false,
            };
          }
          if (args[0] === "serve" && args[1] === "--bg") {
            const match = /:(\d+)$/.exec(args[3] ?? "");
            serveTargetPort = match ? Number(match[1]) : null;
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          }
          if (args[0] === "serve" && args.at(-1) === "off") {
            serveTargetPort = null;
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          }
          return { code: 1, stdout: "", stderr: "unknown", timedOut: false };
        },
        probeEnvironment: async () => ({
          ok: true,
          body: {
            schema: 1,
            environmentId: HOST_ID,
            serverVersion: CODEDEN_VERSION,
            tailscaleIngress: true,
          },
        }),
        probeLoopbackPort: async () => false,
      },
    });
    activeManagers.push(tailscale);
  }

  const probe = opts.probe ?? makeConnectedProbe();
  const routeCtx = {
    network,
    tailscale,
    probeTailscale: async () => probe,
    sessionCookie: () => `codeden_session_${PORT}`,
    tokenCookie: () => `codeden_token_${PORT}`,
    token: INSTALL_TOKEN,
    flags: resolveAfdeskFlags({ remoteAccess: true, tailscaleMobile: Boolean(tailscale) }),
  };

  const app = new Hono();
  if (opts.withSecurityMiddleware) {
    const base = new Set(loopbackOrigins(PORT));
    app.use(
      "*",
      securityMiddleware({
        token: INSTALL_TOKEN,
        cookieName: routeCtx.tokenCookie,
        allowedOrigins: () =>
          new Set([...base, ...[...network.ownHosts()].map((h) => `http://${h}:${PORT}`)]),
        publicPaths: new Set(["/api/health"]),
        remote: {
          enabled: () => network.enabled,
          ownHosts: () => network.ownHosts(),
          port: () => PORT,
          sessionCookieName: routeCtx.sessionCookie,
          verifySession: (t) => {
            const session = network.store.verifySession(t);
            return session && session.scope === undefined ? session : undefined;
          },
          verifyBearerSession: (t, host) => {
            if (!t) return undefined;
            const session = network.store.verifySession(t);
            if (!session?.scope || !session.boundHost) return undefined;
            if (session.boundHost.trim().toLowerCase() !== host.trim().toLowerCase()) {
              return undefined;
            }
            return {
              id: session.id,
              scope: session.scope,
              boundHost: session.boundHost,
            };
          },
        },
        tailscale: tailscale
          ? {
              enabled: () => tailscale.enabled,
              probing: () => tailscale.probing,
              expectedHost: () => tailscale.expectedHost(),
              expectedOrigin: () => tailscale.expectedOrigin(),
              verifyBearerSession: (t, host) => tailscale.verifyBearerSession(t, host),
              consumeWsTicket: (ticket, host) => tailscale.consumeWsTicket(ticket, host),
            }
          : undefined,
      }),
    );
  }

  const api = new Hono()
    .onError((err, c) => errorResponse(err, c))
    .route("/network", networkRoutes(routeCtx))
    .route("/auth", authRoutes(routeCtx));
  app.route("/api", api);

  const send = (
    path: string,
    reqOpts: {
      method?: string;
      peer?: string;
      host?: string;
      headers?: Record<string, string>;
      body?: unknown;
      tailscaleIngress?: boolean;
    } = {},
  ) => {
    const socket: { remoteAddress: string } = { remoteAddress: reqOpts.peer ?? "127.0.0.1" };
    if (reqOpts.tailscaleIngress) {
      setSocketIngress(socket, "tailscale-remote");
    }
    const headers = new Headers(reqOpts.headers);
    const host = reqOpts.host ?? `127.0.0.1:${PORT}`;
    if (!headers.has("host")) headers.set("host", host);
    let body: string | undefined;
    if (reqOpts.body !== undefined) {
      body = JSON.stringify(reqOpts.body);
      if (!headers.has("content-type")) headers.set("content-type", "application/json");
    }
    return Promise.resolve(
      app.request(
        `http://${host}${path}`,
        { method: reqOpts.method ?? "GET", headers, body },
        { incoming: { socket } },
      ),
    );
  };

  return { app, network, store, tailscale, send };
}

describe("probeTailscaleStatus (unit)", () => {
  it("parses running Tailscale status with MagicDNS, CGNAT IPv4, tailnet, and peer reachability", async () => {
    let seenArgs: readonly string[] = [];
    let seenTimeout = 0;
    const execFileFn: TailscaleExecFileFn = async (_file, args, options) => {
      seenArgs = args;
      seenTimeout = options.timeout;
      return { stdout: makeRunningTailscaleJson(), stderr: "" };
    };

    const result = await probeTailscaleStatus({
      execFileFn,
      now: () => Date.parse("2026-11-26T01:00:00.000Z"),
    });

    expect(seenArgs).toEqual(["status", "--json"]);
    expect(seenTimeout).toBe(DEFAULT_TAILSCALE_PROBE_TIMEOUT_MS);
    expect(result).toEqual({
      installed: true,
      connected: true,
      backendState: "Running",
      magicDnsName: MAGIC_DNS,
      tailscaleIpv4: TS_IP,
      tailscaleIps: [TS_IP],
      tailnetName: "studio.ts.net",
      selfHostName: "desk-mac",
      selfOnline: true,
      httpsServeEnabled: true,
      peerCount: 2,
      onlinePeerCount: 1,
      peersReachable: true,
      error: null,
      probedAt: "2026-11-26T01:00:00.000Z",
    });
  });

  it("returns clean NotInstalled fallback when tailscale CLI is missing (ENOENT)", async () => {
    const execFileFn: TailscaleExecFileFn = async () => {
      const err = Object.assign(new Error("spawn tailscale ENOENT"), { code: "ENOENT" });
      throw err;
    };

    const result = await probeTailscaleStatus({ execFileFn });
    expect(result.installed).toBe(false);
    expect(result.connected).toBe(false);
    expect(result.backendState).toBe("NotInstalled");
    expect(result.error?.code).toBe("tailscale_not_installed");
    expect(result.magicDnsName).toBeNull();
    expect(result.tailscaleIpv4).toBeNull();
  });

  it("returns clean timeout fallback without throwing when probe exceeds timeout", async () => {
    const execFileFn: TailscaleExecFileFn = async () => {
      const err = Object.assign(new Error("Command timed out"), {
        killed: true,
        signal: "SIGTERM",
      });
      throw err;
    };

    const result = await probeTailscaleStatus({ execFileFn, timeoutMs: 1_500 });
    expect(result.installed).toBe(true);
    expect(result.connected).toBe(false);
    expect(result.backendState).toBe("Unavailable");
    expect(result.error?.code).toBe("tailscale_probe_timeout");
  });

  it("classifies stopped daemon and NeedsLogin states cleanly", async () => {
    const stopped = await probeTailscaleStatus({
      execFileFn: async () => ({
        stdout: JSON.stringify({ BackendState: "Stopped", Self: { DNSName: `${MAGIC_DNS}.` } }),
        stderr: "",
      }),
    });
    expect(stopped.installed).toBe(true);
    expect(stopped.connected).toBe(false);
    expect(stopped.backendState).toBe("Stopped");
    expect(stopped.error?.code).toBe("tailscale_not_running");

    const needsLogin = await probeTailscaleStatus({
      execFileFn: async () => {
        throw Object.assign(new Error("exit 1"), { stderr: "Tailscale needs login" });
      },
    });
    expect(needsLogin.installed).toBe(true);
    expect(needsLogin.connected).toBe(false);
    expect(needsLogin.backendState).toBe("NeedsLogin");
    expect(needsLogin.error?.code).toBe("tailscale_needs_login");
  });

  it("handles unreadable JSON payloads without throwing", () => {
    const invalid = parseTailscaleProbeJson("{not-json");
    expect(invalid.installed).toBe(true);
    expect(invalid.connected).toBe(false);
    expect(invalid.error?.code).toBe("tailscale_status_invalid");
  });
});

describe("Tailscale host, origin, SSE header, and pairing URI helpers", () => {
  it("validates MagicDNS hostnames and 100.64.0.0/10 CGNAT ranges strictly", () => {
    expect(isTailscaleMagicDnsHost("desk-mac.tail99.ts.net")).toBe(true);
    expect(isTailscaleMagicDnsHost("desk-mac.tail99.ts.net:8443")).toBe(true);
    expect(isTailscaleMagicDnsHost("desk-mac.ts.net.attacker.com")).toBe(false);
    expect(isTailscaleMagicDnsHost("desk-mac.tail99.ts.net/api")).toBe(false);
    expect(isTailscaleMagicDnsHost("desk-mac.tail99.ts.net:99999")).toBe(false);

    expect(isTailscaleCgnatIp("100.64.0.1")).toBe(true);
    expect(isTailscaleCgnatIp("100.127.255.254")).toBe(true);
    expect(isTailscaleCgnatIp("100.63.255.255")).toBe(false);
    expect(isTailscaleCgnatIp("100.128.0.0")).toBe(false);
    expect(isTailscaleCgnatIp("192.168.1.42")).toBe(false);
  });

  it("enforces strict Tailscale origins and never emits wildcard CORS on SSE headers", () => {
    const opts = {
      expectedOrigin: `https://${MAGIC_DNS}`,
      magicDnsName: MAGIC_DNS,
      servePort: 443,
      tailscaleIps: [TS_IP],
      serverPort: PORT,
      lanHosts: [LAN_IP],
    };

    expect(isAllowedTailscaleOrigin(`https://${MAGIC_DNS}`, opts)).toBe(true);
    expect(isAllowedTailscaleOrigin(`http://${TS_IP}:${PORT}`, opts)).toBe(true);
    expect(isAllowedTailscaleOrigin(`http://${LAN_IP}:${PORT}`, opts)).toBe(true);
    expect(isAllowedTailscaleOrigin(`http://127.0.0.1:${PORT}`, opts)).toBe(true);

    expect(isAllowedTailscaleOrigin("*", opts)).toBe(false);
    expect(isAllowedTailscaleOrigin("null", opts)).toBe(false);
    expect(isAllowedTailscaleOrigin("https://evil.example.com", opts)).toBe(false);
    expect(isAllowedTailscaleOrigin(`https://100.64.99.99`, opts)).toBe(false);
    expect(isAllowedTailscaleOrigin(`https://${MAGIC_DNS}/extra`, opts)).toBe(false);
    expect(isAllowedTailscaleOrigin(`https://user:pass@${MAGIC_DNS}`, opts)).toBe(false);

    const matchedSse = buildMobileSseHeaders({
      origin: `https://${MAGIC_DNS}`,
      allowedOrigin: `https://${MAGIC_DNS}`,
    });
    expect(matchedSse["Content-Type"]).toBe("text/event-stream; charset=utf-8");
    expect(matchedSse["Cache-Control"]).toBe("no-cache, no-transform");
    expect(matchedSse["X-Accel-Buffering"]).toBe("no");
    expect(matchedSse["Access-Control-Allow-Origin"]).toBe(`https://${MAGIC_DNS}`);

    const rejectedWildcard = buildMobileSseHeaders({
      origin: `https://${MAGIC_DNS}`,
      allowedOrigin: "*",
    });
    expect(rejectedWildcard["Access-Control-Allow-Origin"]).toBeUndefined();
  });

  it("builds agentflow://pair URI and prefers Tailscale over LAN with clean LAN fallback", () => {
    const tsPayload = buildMobilePairPayload({
      probe: makeConnectedProbe(),
      serveStatus: null,
      networkCandidates: [
        {
          kind: "local",
          label: "This computer",
          interfaceName: null,
          host: "localhost",
          url: `http://localhost:${PORT}`,
        },
        {
          kind: "lan",
          label: "en0",
          interfaceName: "en0",
          host: LAN_IP,
          url: `http://${LAN_IP}:${PORT}`,
        },
      ],
      serverPort: PORT,
      token: "cds_test_token",
    });

    expect(tsPayload.transport).toBe("tailscale_vpn");
    expect(tsPayload.recommendedBaseUrl).toBe(`https://${MAGIC_DNS}`);
    expect(tsPayload.tailscaleBaseUrl).toBe(`https://${MAGIC_DNS}`);
    expect(tsPayload.tailscaleVpnUrl).toBe(`http://${TS_IP}:${PORT}`);
    expect(tsPayload.lanBaseUrl).toBe(`http://${LAN_IP}:${PORT}`);
    expect(tsPayload.agUiTemplate).toBe(MOBILE_AG_UI_STREAM_TEMPLATE);

    const parsedUri = new URL(tsPayload.pairUri);
    expect(parsedUri.protocol).toBe("agentflow:");
    expect(parsedUri.hostname).toBe("pair");
    expect(parsedUri.searchParams.get("host")).toBe(`https://${MAGIC_DNS}`);
    expect(parsedUri.searchParams.get("tailscaleHost")).toBe(`https://${MAGIC_DNS}`);
    expect(parsedUri.searchParams.get("lanHost")).toBe(`http://${LAN_IP}:${PORT}`);
    expect(parsedUri.searchParams.get("token")).toBe("cds_test_token");
    expect(parsedUri.searchParams.get("version")).toBe(CODEDEN_VERSION);
    expect(parsedUri.searchParams.get("agUiTemplate")).toBe(MOBILE_AG_UI_STREAM_TEMPLATE);

    const lanFallback = buildMobilePairPayload({
      probe: makeOfflineProbe(),
      serveStatus: null,
      networkCandidates: [
        {
          kind: "lan",
          label: "en0",
          interfaceName: "en0",
          host: LAN_IP,
          url: `http://${LAN_IP}:${PORT}`,
        },
      ],
      serverPort: PORT,
    });
    expect(lanFallback.transport).toBe("lan");
    expect(lanFallback.recommendedBaseUrl).toBe(`http://${LAN_IP}:${PORT}`);
    expect(lanFallback.tailscaleBaseUrl).toBeNull();
    expect(lanFallback.lanBaseUrl).toBe(`http://${LAN_IP}:${PORT}`);

    const directUri = buildMobilePairingUri({
      host: `http://${LAN_IP}:${PORT}`,
      lanHost: `http://${LAN_IP}:${PORT}`,
    });
    expect(new URL(directUri).searchParams.get("token")).toBeNull();
  });
});

describe("Network mobile pairing & Tailscale probe routes (integration)", () => {
  it("fails closed for unauthenticated local, remote LAN, and Tailscale ingress callers", async () => {
    const harness = createRouteTestHarness({ probe: makeConnectedProbe() });

    const unauthGet = await harness.send("/api/network/mobile-pair");
    expect(unauthGet.status).toBe(401);

    const unauthPost = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      body: {},
    });
    expect(unauthPost.status).toBe(401);

    const unauthProbe = await harness.send("/api/network/tailscale/probe");
    expect(unauthProbe.status).toBe(401);

    const remoteGet = await harness.send("/api/network/mobile-pair", {
      peer: REMOTE_PEER,
      headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
    });
    expect(remoteGet.status).toBe(403);

    const remotePost = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      peer: REMOTE_PEER,
      headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
      body: {},
    });
    expect(remotePost.status).toBe(403);

    const tsIngressPost = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      tailscaleIngress: true,
      headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
      body: {},
    });
    expect(tsIngressPost.status).toBe(403);
  });

  it("returns read-only discovery without credentials on GET and mints revocable token on POST", async () => {
    const harness = createRouteTestHarness({
      probe: makeConnectedProbe(),
      withSecurityMiddleware: true,
    });
    const authHeaders = { authorization: `Bearer ${INSTALL_TOKEN}` };

    const probeRes = await harness.send("/api/network/tailscale/probe", { headers: authHeaders });
    expect(probeRes.status).toBe(200);
    expect(probeRes.headers.get("cache-control")).toBe("no-store");
    const probeBody = (await probeRes.json()) as TailscaleProbeResult;
    expect(probeBody.connected).toBe(true);
    expect(probeBody.magicDnsName).toBe(MAGIC_DNS);

    const getRes = await harness.send("/api/network/mobile-pair", { headers: authHeaders });
    expect(getRes.status).toBe(200);
    expect(getRes.headers.get("cache-control")).toBe("no-store");
    const getBody = (await getRes.json()) as MobilePairResponse;
    expect(getBody.recommendedBaseUrl).toBe(`https://${MAGIC_DNS}`);
    expect(getBody.lanBaseUrl).toBe(`http://${LAN_IP}:${PORT}`);
    expect(getBody.pairing).toBeNull();
    expect(new URL(getBody.pairUri).searchParams.get("token")).toBeNull();
    expect(getBody.pairUri).not.toContain(INSTALL_TOKEN);

    const postRes = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      headers: authHeaders,
      body: { scope: "mobile:readonly", deviceLabel: "Pixel 9 Pro" },
    });
    expect(postRes.status).toBe(200);
    expect(postRes.headers.get("cache-control")).toBe("no-store");
    const postBody = (await postRes.json()) as MobilePairResponse;
    expect(postBody.pairing?.mode).toBe("token");
    expect(postBody.pairing?.scope).toBe("mobile:readonly");
    expect(postBody.pairing?.sessionId).toBeTruthy();

    const mintedToken = new URL(postBody.pairUri).searchParams.get("token");
    expect(mintedToken).toMatch(/^cds_/);
    expect(mintedToken).not.toBe(INSTALL_TOKEN);

    const verified = harness.store.verifySession(mintedToken ?? undefined);
    expect(verified?.id).toBe(postBody.pairing?.sessionId);
    expect(verified?.scope).toBe("mobile:readonly");
    expect(verified?.boundHost).toBe(MAGIC_DNS);
  });

  it("rejects untrusted Origin headers on mobile-pair without wildcard CORS", async () => {
    const harness = createRouteTestHarness({ probe: makeConnectedProbe() });
    const authHeaders = { authorization: `Bearer ${INSTALL_TOKEN}` };

    const evilOriginRes = await harness.send("/api/network/mobile-pair", {
      headers: { ...authHeaders, origin: "https://evil.attacker.test" },
    });
    expect(evilOriginRes.status).toBe(403);
    expect(evilOriginRes.headers.get("access-control-allow-origin")).toBeNull();

    const allowedOriginRes = await harness.send("/api/network/mobile-pair", {
      headers: { ...authHeaders, origin: `https://${MAGIC_DNS}` },
    });
    expect(allowedOriginRes.status).toBe(200);
    expect(allowedOriginRes.headers.get("access-control-allow-origin")).toBe(
      `https://${MAGIC_DNS}`,
    );
    expect(allowedOriginRes.headers.get("vary")).toContain("Origin");
  });

  it("supports Tailscale Serve exchange pairing roundtrip and optional ?probe=1 on /tailscale", async () => {
    const harness = createRouteTestHarness({
      probe: makeConnectedProbe(),
      withTailscaleServe: true,
    });
    const authHeaders = { authorization: `Bearer ${INSTALL_TOKEN}` };

    const preEnableExchange = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      headers: authHeaders,
      body: { mode: "exchange" },
    });
    expect(preEnableExchange.status).toBe(409);

    const enableRes = await harness.send("/api/network/tailscale/enable", {
      method: "POST",
      headers: authHeaders,
      body: {},
    });
    expect(enableRes.status).toBe(200);

    const tsWithProbe = await harness.send("/api/network/tailscale?probe=1", {
      headers: authHeaders,
    });
    expect(tsWithProbe.status).toBe(200);
    const tsWithProbeBody = (await tsWithProbe.json()) as {
      enabled: boolean;
      vpn: TailscaleProbeResult;
    };
    expect(tsWithProbeBody.enabled).toBe(true);
    expect(tsWithProbeBody.vpn.magicDnsName).toBe(MAGIC_DNS);

    const pairRes = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      headers: authHeaders,
      body: { scope: "mobile:standard" },
    });
    expect(pairRes.status).toBe(200);
    const pairBody = (await pairRes.json()) as MobilePairResponse;
    expect(pairBody.transport).toBe("tailscale_serve");
    expect(pairBody.pairing?.mode).toBe("exchange");
    expect(pairBody.pairing?.code).toMatch(/^afp_/);
    expect(pairBody.pairing?.env).toBe(HOST_ID);

    const uri = new URL(pairBody.pairUri);
    expect(uri.searchParams.get("code")).toBe(pairBody.pairing?.code);
    expect(uri.searchParams.get("env")).toBe(HOST_ID);
    expect(uri.searchParams.get("token")).toBeNull();

    const exchangeRes = await harness.send("/api/auth/pair/exchange", {
      method: "POST",
      tailscaleIngress: true,
      host: MAGIC_DNS,
      headers: { origin: `https://${MAGIC_DNS}` },
      body: {
        code: pairBody.pairing?.code,
        deviceLabel: "iPhone 16 Pro",
        env: HOST_ID,
      },
    });
    expect(exchangeRes.status).toBe(200);
    const exchanged = (await exchangeRes.json()) as {
      sessionToken: string;
      boundHost: string;
      scope: string;
    };
    expect(exchanged.sessionToken).toMatch(/^cds_/);
    expect(exchanged.boundHost).toBe(MAGIC_DNS);
    expect(exchanged.scope).toBe("mobile:standard");
  });

  it("stores a biometric-bound device key from the pairing exchange, and refuses a malformed one without burning the code", async () => {
    const harness = createRouteTestHarness({
      probe: makeConnectedProbe(),
      withTailscaleServe: true,
    });
    const authHeaders = { authorization: `Bearer ${INSTALL_TOKEN}` };
    await harness.send("/api/network/tailscale/enable", {
      method: "POST",
      headers: authHeaders,
      body: {},
    });
    const pairRes = await harness.send("/api/network/mobile-pair", {
      method: "POST",
      headers: authHeaders,
      body: { scope: "mobile:standard" },
    });
    const pairBody = (await pairRes.json()) as MobilePairResponse;
    const exchange = (biometricPublicKey: string) =>
      harness.send("/api/auth/pair/exchange", {
        method: "POST",
        tailscaleIngress: true,
        host: MAGIC_DNS,
        headers: { origin: `https://${MAGIC_DNS}` },
        body: {
          code: pairBody.pairing?.code,
          deviceLabel: "iPhone 16 Pro",
          env: HOST_ID,
          biometricPublicKey,
        },
      });

    const rsa = generateKeyPairSync("rsa", { modulusLength: 2048 }).publicKey;
    const rsaSpki = rsa.export({ format: "der", type: "spki" }).toString("base64");
    expect((await exchange(rsaSpki)).status).toBe(400);
    expect((await exchange("not-a-key!")).status).toBe(400);

    const ec = generateKeyPairSync("ec", { namedCurve: "prime256v1" }).publicKey;
    const spki = ec.export({ format: "der", type: "spki" }).toString("base64");
    const ok = await exchange(spki);
    expect(ok.status).toBe(200);
    const { sessionId } = (await ok.json()) as { sessionId: string };
    expect(
      harness.store.liveSessions().find((session) => session.id === sessionId)?.biometricPublicKey,
    ).toBe(spki);
  });

  it("authenticates minted mobile Bearer sessions through remoteGate on allowed routes + AG-UI SSE and fails closed on wrong host, denied paths, or readonly mutations", async () => {
    const dir = createTempDir();
    const store = new RemoteAccessStore(join(dir, "remote-access.json"));
    const listener = new FakeListener();
    const network = new NetworkAccess({
      store,
      listener: listener as unknown as HttpListener,
      interfaces: () => ({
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
        utun3: [
          {
            address: TS_IP,
            family: "IPv4",
            internal: false,
            netmask: "255.192.0.0",
            mac: "00:00:00:00:00:00",
            cidr: `${TS_IP}/10`,
          },
        ],
      }),
      enabled: true,
    });
    await network.setPassword({ password: "maple-river-quiet-orbit-candle" });
    await network.setEnabled(true);

    const opened = openDatabase(":memory:");
    const now = Date.now();
    opened.client
      .prepare(
        `INSERT INTO bots (
           bot_id, slug, display_name, kind, role, soul_sha256,
           autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
         ) VALUES ('bot_mobile_1', 'mobile-bot', 'Mobile Bot', 'primary', 'ops', ?, 1, 1, 1, 'active', ?, ?)`,
      )
      .run("a".repeat(64), now, now);
    const broadcaster = createBotRealtimeBroadcaster({
      hub: { broadcastBotEvent: () => {} },
    });

    const routeCtx = {
      network,
      probeTailscale: async () =>
        makeConnectedProbe({
          magicDnsName: null,
          httpsServeEnabled: false,
          tailscaleIpv4: TS_IP,
          tailscaleIps: [TS_IP],
        }),
      sessionCookie: () => `codeden_session_${PORT}`,
      tokenCookie: () => `codeden_token_${PORT}`,
      token: INSTALL_TOKEN,
      flags: resolveAfdeskFlags({ remoteAccess: true }),
    };

    const app = new Hono();
    const base = new Set(loopbackOrigins(PORT));
    app.use(
      "*",
      securityMiddleware({
        token: INSTALL_TOKEN,
        cookieName: routeCtx.tokenCookie,
        allowedOrigins: () =>
          new Set([...base, ...[...network.ownHosts()].map((h) => `http://${h}:${PORT}`)]),
        publicPaths: new Set(["/api/health"]),
        loopbackOnlyPaths: new Set(["/mcp"]),
        remote: {
          enabled: () => network.enabled,
          ownHosts: () => network.ownHosts(),
          port: () => PORT,
          sessionCookieName: routeCtx.sessionCookie,
          verifySession: (t) => {
            const session = network.store.verifySession(t);
            return session && session.scope === undefined ? session : undefined;
          },
          verifyBearerSession: (t, host) => {
            if (!t) return undefined;
            const session = network.store.verifySession(t);
            if (!session?.scope || !session.boundHost) return undefined;
            if (session.boundHost.trim().toLowerCase() !== host.trim().toLowerCase()) {
              return undefined;
            }
            return {
              id: session.id,
              scope: session.scope,
              boundHost: session.boundHost,
            };
          },
        },
      }),
    );

    const api = new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route("/network", networkRoutes(routeCtx))
      .route("/auth", authRoutes(routeCtx))
      .route("/ag-ui", agUiRoutes({ db: opened.client, broadcaster }))
      .get("/bots", (c) => c.json({ bots: ["bot_mobile_1"] }))
      .post("/bots/bot_mobile_1/runs", (c) => c.json({ started: true }))
      .get("/secrets", (c) => c.json({ secret: "should-not-reach" }));
    app.route("/api", api);

    const sendReq = (
      path: string,
      reqOpts: {
        method?: string;
        peer?: string;
        host?: string;
        headers?: Record<string, string>;
        body?: unknown;
      } = {},
    ) => {
      const headers = new Headers(reqOpts.headers);
      const host = reqOpts.host ?? `127.0.0.1:${PORT}`;
      if (!headers.has("host")) headers.set("host", host);
      let body: string | undefined;
      if (reqOpts.body !== undefined) {
        body = JSON.stringify(reqOpts.body);
        if (!headers.has("content-type")) headers.set("content-type", "application/json");
      }
      return Promise.resolve(
        app.request(
          `http://${host}${path}`,
          { method: reqOpts.method ?? "GET", headers, body },
          { incoming: { socket: { remoteAddress: reqOpts.peer ?? "127.0.0.1" } } },
        ),
      );
    };

    try {
      const readonlyPairRes = await sendReq("/api/network/mobile-pair", {
        method: "POST",
        headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
        body: { scope: "mobile:readonly", deviceLabel: "Pixel Readonly" },
      });
      expect(readonlyPairRes.status).toBe(200);
      const readonlyPair = (await readonlyPairRes.json()) as MobilePairResponse;
      const readonlyToken = new URL(readonlyPair.pairUri).searchParams.get("token");
      expect(readonlyToken).toMatch(/^cds_/);
      expect(readonlyPair.pairing?.host).toBe(`${TS_IP}:${PORT}`);

      const standardPairRes = await sendReq("/api/network/mobile-pair", {
        method: "POST",
        headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
        body: { scope: "mobile:standard", deviceLabel: "Pixel Standard" },
      });
      expect(standardPairRes.status).toBe(200);
      const standardPair = (await standardPairRes.json()) as MobilePairResponse;
      const standardToken = new URL(standardPair.pairUri).searchParams.get("token");
      expect(standardToken).toMatch(/^cds_/);

      const allowedBots = await sendReq("/api/bots", {
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${readonlyToken}` },
      });
      expect(allowedBots.status).toBe(200);

      const agUiRes = await sendReq("/api/ag-ui/bots/bot_mobile_1/stream?once=1", {
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${readonlyToken}` },
      });
      expect(agUiRes.status).toBe(200);
      expect(agUiRes.headers.get("content-type")).toContain("text/event-stream");
      const sseBody = await agUiRes.text();
      expect(sseBody).toContain("STATE_SNAPSHOT");

      const wrongOwnHost = await sendReq("/api/bots", {
        peer: REMOTE_PEER,
        host: `${LAN_IP}:${PORT}`,
        headers: { authorization: `Bearer ${readonlyToken}` },
      });
      expect(wrongOwnHost.status).toBe(401);

      const foreignHost = await sendReq("/api/bots", {
        peer: REMOTE_PEER,
        host: `evil.example:${PORT}`,
        headers: { authorization: `Bearer ${readonlyToken}` },
      });
      expect(foreignHost.status).toBe(403);

      const deniedSecrets = await sendReq("/api/secrets", {
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${standardToken}` },
      });
      expect(deniedSecrets.status).toBe(403);

      const deniedNetwork = await sendReq("/api/network/mobile-pair", {
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${standardToken}` },
      });
      expect(deniedNetwork.status).toBe(403);

      const readonlyMutation = await sendReq("/api/bots/bot_mobile_1/runs", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${readonlyToken}` },
        body: {},
      });
      expect(readonlyMutation.status).toBe(403);

      const standardMutation = await sendReq("/api/bots/bot_mobile_1/runs", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${standardToken}` },
        body: {},
      });
      expect(standardMutation.status).toBe(200);

      const mobileAsCookie = await sendReq("/api/bots", {
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { cookie: `codeden_session_${PORT}=${readonlyToken}` },
      });
      expect(mobileAsCookie.status).toBe(401);

      const signInRes = await sendReq("/api/auth/sign-in", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${LAN_IP}:${PORT}`,
        body: { password: "maple-river-quiet-orbit-candle" },
      });
      expect(signInRes.status).toBe(200);
      const cookieHeader = (signInRes.headers.get("set-cookie") ?? "").split(";")[0] ?? "";
      const cookieBots = await sendReq("/api/bots", {
        peer: REMOTE_PEER,
        host: `${LAN_IP}:${PORT}`,
        headers: { cookie: cookieHeader },
      });
      expect(cookieBots.status).toBe(200);
    } finally {
      opened.close();
    }
  });

  it("enforces biometric-gated remote mobile ticket issuance and dispatch through remoteGate", async () => {
    const dir = createTempDir();
    const store = new RemoteAccessStore(join(dir, "remote-access.json"));
    const listener = new FakeListener();
    const network = new NetworkAccess({
      store,
      listener: listener as unknown as HttpListener,
      interfaces: () => ({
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
        utun3: [
          {
            address: TS_IP,
            family: "IPv4",
            internal: false,
            netmask: "255.192.0.0",
            mac: "00:00:00:00:00:00",
            cidr: `${TS_IP}/10`,
          },
        ],
      }),
      enabled: true,
    });
    await network.setPassword({ password: "maple-river-quiet-orbit-candle" });
    await network.setEnabled(true);

    const opened = openDatabase(":memory:");
    const nowMs = Date.now();
    opened.client
      .prepare(
        `INSERT INTO bots (
           bot_id, slug, display_name, kind, role, soul_sha256,
           autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
         ) VALUES ('bot_ticket_1', 'ticket-bot', 'Ticket Bot', 'primary', 'ops', ?, 1, 1, 1, 'active', ?, ?)`,
      )
      .run("b".repeat(64), nowMs, nowMs);

    const botPlatform = createBotPlatformWiring({
      db: opened.client,
      homeDir: dir,
      afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
      resolveRepoPath: () => dir,
      runners: singleRunner(runnerPort(() => undefined)),
    });
    const broadcaster = createBotRealtimeBroadcaster({
      hub: { broadcastBotEvent: () => {} },
    });

    const sendSha = createHash("sha256").update("mobile-send-approval-1").digest("hex");
    createApprovalRequestRecord(
      opened.client,
      {
        approvalId: "apr-mob-send-1",
        botId: "bot_ticket_1",
        runId: "run-mob-1",
        actionId: "mail.send",
        actionClass: "send",
        reversible: false,
        tainted: false,
        payloadSha256: sendSha,
        ttlSec: 300,
      },
      nowMs,
    );

    const secondSha = createHash("sha256").update("mobile-send-approval-2").digest("hex");
    createApprovalRequestRecord(
      opened.client,
      {
        approvalId: "apr-mob-send-2",
        botId: "bot_ticket_1",
        runId: "run-mob-2",
        actionId: "mail.send",
        actionClass: "send",
        reversible: false,
        tainted: false,
        payloadSha256: secondSha,
        ttlSec: 300,
      },
      nowMs,
    );

    const routeCtx = {
      network,
      probeTailscale: async () =>
        makeConnectedProbe({
          magicDnsName: null,
          httpsServeEnabled: false,
          tailscaleIpv4: TS_IP,
          tailscaleIps: [TS_IP],
        }),
      sessionCookie: () => `codeden_session_${PORT}`,
      tokenCookie: () => `codeden_token_${PORT}`,
      token: INSTALL_TOKEN,
      flags: resolveAfdeskFlags({ remoteAccess: true }),
    };

    const app = new Hono();
    const base = new Set(loopbackOrigins(PORT));
    app.use(
      "*",
      securityMiddleware({
        token: INSTALL_TOKEN,
        cookieName: routeCtx.tokenCookie,
        allowedOrigins: () =>
          new Set([...base, ...[...network.ownHosts()].map((h) => `http://${h}:${PORT}`)]),
        publicPaths: new Set(["/api/health"]),
        loopbackOnlyPaths: new Set(["/mcp"]),
        remote: {
          enabled: () => network.enabled,
          ownHosts: () => network.ownHosts(),
          port: () => PORT,
          sessionCookieName: routeCtx.sessionCookie,
          verifySession: (t) => {
            const session = network.store.verifySession(t);
            return session && session.scope === undefined ? session : undefined;
          },
          verifyBearerSession: (t, host) => {
            if (!t) return undefined;
            const session = network.store.verifySession(t);
            if (!session?.scope || !session.boundHost) return undefined;
            if (session.boundHost.trim().toLowerCase() !== host.trim().toLowerCase()) {
              return undefined;
            }
            return {
              id: session.id,
              scope: session.scope,
              boundHost: session.boundHost,
            };
          },
        },
      }),
    );

    const api = new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route("/network", networkRoutes(routeCtx))
      .route("/auth", authRoutes(routeCtx))
      .route(
        "/bots",
        createBotsRoutes({
          db: opened.client,
          botPlatform,
          broadcaster,
          resolveActor: resolveBotRouteActor,
        }),
      );
    app.route("/api", api);

    const sendReq = (
      path: string,
      reqOpts: {
        method?: string;
        peer?: string;
        host?: string;
        headers?: Record<string, string>;
        body?: unknown;
      } = {},
    ) => {
      const headers = new Headers(reqOpts.headers);
      const host = reqOpts.host ?? `127.0.0.1:${PORT}`;
      if (!headers.has("host")) headers.set("host", host);
      let body: string | undefined;
      if (reqOpts.body !== undefined) {
        body = JSON.stringify(reqOpts.body);
        if (!headers.has("content-type")) headers.set("content-type", "application/json");
      }
      return Promise.resolve(
        app.request(
          `http://${host}${path}`,
          { method: reqOpts.method ?? "GET", headers, body },
          { incoming: { socket: { remoteAddress: reqOpts.peer ?? "127.0.0.1" } } },
        ),
      );
    };

    try {
      const roPair = (await (
        await sendReq("/api/network/mobile-pair", {
          method: "POST",
          headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
          body: { scope: "mobile:readonly", deviceLabel: "ReadOnly Phone" },
        })
      ).json()) as MobilePairResponse;
      const roToken = new URL(roPair.pairUri).searchParams.get("token");

      const stdPair = (await (
        await sendReq("/api/network/mobile-pair", {
          method: "POST",
          headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
          body: { scope: "mobile:standard", deviceLabel: "Owner Phone" },
        })
      ).json()) as MobilePairResponse;
      const stdToken = new URL(stdPair.pairUri).searchParams.get("token");
      const stdSessionId = stdPair.pairing?.sessionId ?? "";

      const otherStdPair = (await (
        await sendReq("/api/network/mobile-pair", {
          method: "POST",
          headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
          body: { scope: "mobile:standard", deviceLabel: "Second Phone" },
        })
      ).json()) as MobilePairResponse;
      const otherStdToken = new URL(otherStdPair.pairUri).searchParams.get("token");

      const roIssueRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${roToken}` },
        body: {
          approvalId: "apr-mob-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
          biometricVerified: true,
        },
      });
      expect(roIssueRes.status).toBe(403);
      expect(((await roIssueRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "mobile_scope_denied",
      );

      const noBioRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${stdToken}` },
        body: {
          approvalId: "apr-mob-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
        },
      });
      // Issuing a ticket is harmless; the biometric gate is at dispatch (see bots-biometric-signing).
      expect(noBioRes.status).toBe(201);

      const falseBioRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${stdToken}` },
        body: {
          approvalId: "apr-mob-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
          biometricVerified: false,
        },
      });
      expect(falseBioRes.status).toBe(201);

      const spoofedRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: {
          "x-forwarded-for": "127.0.0.1",
          "x-test-actor-kind": "desktop_owner",
        },
        body: {
          approvalId: "apr-mob-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
          biometricVerified: true,
        },
      });
      expect(spoofedRes.status).toBe(401);

      const signInRes = await sendReq("/api/auth/sign-in", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${LAN_IP}:${PORT}`,
        body: { password: "maple-river-quiet-orbit-candle" },
      });
      const webCookie = (signInRes.headers.get("set-cookie") ?? "").split(";")[0] ?? "";
      const webCookieIssueRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${LAN_IP}:${PORT}`,
        headers: { cookie: webCookie },
        body: {
          approvalId: "apr-mob-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
          biometricVerified: true,
        },
      });
      expect(webCookieIssueRes.status).toBe(401);

      const issuedRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${stdToken}` },
        body: {
          approvalId: "apr-mob-send-1",
          action: "approve",
          payloadSha256: sendSha,
          policyEpoch: 1,
          biometricVerified: true,
        },
      });
      expect(issuedRes.status).toBe(201);
      const issuedJson = (await issuedRes.json()) as {
        ticket: {
          ticketId: string;
          channel: string;
          deviceBinding: string;
          mac: string;
        };
      };
      expect(issuedJson.ticket.channel).toBe("mobile");
      expect(issuedJson.ticket.deviceBinding).toBe(stdSessionId);

      const stolenDispatchRes = await sendReq("/api/bots/tickets/dispatch", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${otherStdToken}` },
        body: { kind: "ticket", ticket: issuedJson.ticket },
      });
      expect(stolenDispatchRes.status).toBe(403);
      expect(((await stolenDispatchRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "device_binding_mismatch",
      );

      const dispatchRes = await sendReq("/api/bots/tickets/dispatch", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${stdToken}` },
        body: { kind: "ticket", ticket: issuedJson.ticket },
      });
      expect(dispatchRes.status).toBe(200);
      const dispatchJson = (await dispatchRes.json()) as {
        dispatched: boolean;
        domainEffect: string;
      };
      expect(dispatchJson.dispatched).toBe(true);
      expect(dispatchJson.domainEffect).toBe("approval_approved");

      const approvalRow = opened.client
        .prepare("SELECT status, approved_by, channel FROM bot_approvals WHERE approval_id = ?")
        .get("apr-mob-send-1") as { status: string; approved_by: string; channel: string };
      expect(approvalRow).toEqual({
        status: "approved",
        approved_by: stdSessionId,
        channel: "mobile",
      });

      const replayRes = await sendReq("/api/bots/tickets/dispatch", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${stdToken}` },
        body: { kind: "ticket", ticket: issuedJson.ticket },
      });
      expect(replayRes.status).toBe(409);

      const estopRes = await sendReq("/api/bots/estop", {
        method: "POST",
        headers: { authorization: `Bearer ${INSTALL_TOKEN}` },
        body: { active: true, reason: "test-estop" },
      });
      expect(estopRes.status).toBe(200);

      const estopIssueRes = await sendReq("/api/bots/tickets/issue", {
        method: "POST",
        peer: REMOTE_PEER,
        host: `${TS_IP}:${PORT}`,
        headers: { authorization: `Bearer ${stdToken}` },
        body: {
          approvalId: "apr-mob-send-2",
          action: "approve",
          payloadSha256: secondSha,
          policyEpoch: 1,
          biometricVerified: true,
        },
      });
      expect(estopIssueRes.status).toBe(409);
      expect(((await estopIssueRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "E_ESTOP",
      );
    } finally {
      opened.close();
    }
  });
});
