import { existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { createServer, request as httpRequest } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  PairExchangeResponse,
  TailscalePairResponse,
  TailscaleStatus,
  WsTicketResponse,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import WebSocket from "ws";
import { DEFAULT_AFDESK_FLAGS } from "../src/afdesk-flags";
import { HttpListener } from "../src/network/listener";
import { RemoteAccessStore } from "../src/network/store";
import {
  classifyTailscaleStderr,
  type TailscaleCommandRunner,
  type TailscaleEnvironmentProbe,
  TailscaleServeAdapter,
  TailscaleServeHttpsDisabledError,
} from "../src/network/tailscale";
import { type RunningServer, startServer } from "../src/server";

const TOKEN = "a".repeat(64);
const MAGIC_DNS = "box.tail.ts.net";
const MAGIC_ORIGIN = `https://${MAGIC_DNS}`;
const HOST_ID = "01900000-0000-7000-8000-000000000444";

const tempDirs: string[] = [];
const activeServers: RunningServer[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(async () => {
  while (activeServers.length > 0) {
    await activeServers.pop()?.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function rawHttpRequest(opts: {
  port: number;
  method: string;
  path: string;
  headers?: Record<string, string>;
  body?: unknown;
}): Promise<{
  status: number;
  headers: Record<string, string | string[] | undefined>;
  text: string;
}> {
  return new Promise((resolve, reject) => {
    const payload = opts.body === undefined ? undefined : JSON.stringify(opts.body);
    const headers: Record<string, string> = {
      ...(payload !== undefined
        ? {
            "content-type": "application/json",
            "content-length": String(Buffer.byteLength(payload)),
          }
        : {}),
      ...opts.headers,
    };
    const req = httpRequest(
      {
        host: "127.0.0.1",
        port: opts.port,
        method: opts.method,
        path: opts.path,
        headers,
      },
      (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (chunk: Buffer) => chunks.push(chunk));
        res.on("end", () => {
          resolve({
            status: res.statusCode ?? 0,
            headers: res.headers,
            text: Buffer.concat(chunks).toString("utf8"),
          });
        });
      },
    );
    req.on("error", reject);
    if (payload !== undefined) req.write(payload);
    req.end();
  });
}

function createFakeTailscaleHarness(
  opts: {
    initialServeJson?: string;
    probeOverride?: TailscaleEnvironmentProbe;
    portAlive?: boolean;
    statusResult?: { code: number; stdout: string; stderr: string };
  } = {},
) {
  const commands: string[][] = [];
  let activeServeTargetPort: number | null = null;
  let initialServeJson = opts.initialServeJson ?? "{}";

  const runCommand: TailscaleCommandRunner = async (args) => {
    commands.push([...args]);
    if (args[0] === "status" && args[1] === "--json") {
      if (opts.statusResult) return { ...opts.statusResult, timedOut: false };
      return {
        code: 0,
        stdout: JSON.stringify({
          BackendState: "Running",
          Self: {
            DNSName: `${MAGIC_DNS}.`,
            TailscaleIPs: ["100.64.10.20"],
            CapMap: { https: [] },
          },
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (args[0] === "serve" && args[1] === "status" && args[2] === "--json") {
      if (activeServeTargetPort !== null) {
        return {
          code: 0,
          stdout: JSON.stringify({
            Web: {
              [`${MAGIC_DNS}:443`]: {
                Handlers: { "/": { Proxy: `http://127.0.0.1:${activeServeTargetPort}` } },
              },
            },
          }),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: initialServeJson, stderr: "", timedOut: false };
    }
    if (args[0] === "serve" && args[1] === "--bg") {
      const targetArg = args[3] ?? "";
      const portMatch = /:(\d+)$/.exec(targetArg);
      activeServeTargetPort = portMatch ? Number(portMatch[1]) : null;
      return { code: 0, stdout: "Available within your tailnet\n", stderr: "", timedOut: false };
    }
    if (args[0] === "serve" && args.at(-1) === "off") {
      activeServeTargetPort = null;
      initialServeJson = "{}";
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    }
    return { code: 1, stdout: "", stderr: "unknown", timedOut: false };
  };

  const probeEnvironment: TailscaleEnvironmentProbe =
    opts.probeOverride ??
    (async () => {
      if (activeServeTargetPort === null) return { ok: false };
      const res = await rawHttpRequest({
        port: activeServeTargetPort,
        method: "GET",
        path: "/.well-known/afdesk/environment",
        headers: { host: MAGIC_DNS },
      });
      if (res.status !== 200) return { ok: false };
      return { ok: true, body: JSON.parse(res.text) };
    });

  return {
    commands,
    getActiveServeTargetPort: () => activeServeTargetPort,
    setForeignServeJson: (json: string) => {
      activeServeTargetPort = null;
      initialServeJson = json;
    },
    adapter: {
      runCommand,
      probeEnvironment,
      probeLoopbackPort: async () => opts.portAlive ?? false,
    },
  };
}

async function startTailscaleServer(
  opts: {
    tailscaleMobile?: boolean;
    remoteAccess?: boolean;
    now?: () => number;
    harness?: ReturnType<typeof createFakeTailscaleHarness>;
  } = {},
) {
  const dir = makeTempDir("afdesk-ts-mobile-");
  const harness = opts.harness ?? createFakeTailscaleHarness();
  const server = await startServer({
    port: 0,
    dataDir: dir,
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    userHome: dir,
    hostId: HOST_ID,
    afdeskFlags: {
      tailscaleMobile: opts.tailscaleMobile ?? true,
      remoteAccess: opts.remoteAccess ?? false,
    },
    tailscaleMobile: {
      adapter: harness.adapter,
      now: opts.now,
    },
  });
  activeServers.push(server);
  return { server, dir, harness };
}

async function enableAndPair(
  server: RunningServer,
  scope: "mobile:standard" | "mobile:readonly" = "mobile:standard",
) {
  const enableRes = await rawHttpRequest({
    port: server.port,
    method: "POST",
    path: "/api/network/tailscale/enable",
    headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
    body: {},
  });
  expect(enableRes.status, enableRes.text).toBe(200);
  const tsStatus = JSON.parse(enableRes.text) as TailscaleStatus;
  expect(tsStatus.enabled).toBe(true);
  expect(tsStatus.tsIngressPort).toBeGreaterThan(0);

  const pairRes = await rawHttpRequest({
    port: server.port,
    method: "POST",
    path: "/api/network/tailscale/pair",
    headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
    body: { scope },
  });
  expect(pairRes.status, pairRes.text).toBe(200);
  expect(pairRes.headers["cache-control"]).toBe("no-store");
  const pair = JSON.parse(pairRes.text) as TailscalePairResponse;
  expect(pair.scope).toBe(scope);
  expect(pair.host).toBe(MAGIC_DNS);
  expect(pair.qrUri).toContain(`scope=${encodeURIComponent(scope)}`);

  const tsPort = tsStatus.tsIngressPort as number;
  const exRes = await rawHttpRequest({
    port: tsPort,
    method: "POST",
    path: "/api/auth/pair/exchange",
    headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
    body: { code: pair.code, deviceLabel: "iPhone 16 Pro", env: HOST_ID },
  });
  expect(exRes.status, exRes.text).toBe(200);
  expect(exRes.headers["cache-control"]).toBe("no-store");
  const exchanged = JSON.parse(exRes.text) as PairExchangeResponse;
  return { tsPort, tsStatus, pair, exchanged };
}

describe("AgentFlow Mobile over Tailscale — Security Negative-Test Matrix (T1-T11 + T3-NEW-4)", () => {
  it("T5 & T6: preserves remoteAccess=false and tailscaleMobile=false defaults and refuses 0.0.0.0 binds", async () => {
    expect(DEFAULT_AFDESK_FLAGS.remoteAccess).toBe(false);
    expect(DEFAULT_AFDESK_FLAGS.tailscaleMobile).toBe(false);

    const dir = makeTempDir("afdesk-ts-t5-");
    const store = new RemoteAccessStore(join(dir, "remote-access.json"));
    await store.setPassword("alpha-bravo-charlie-delta-echo");
    store.setEnabled(true);

    const defaultServer = await startServer({
      port: 0,
      dataDir: dir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      userHome: dir,
      hostId: HOST_ID,
    });
    activeServers.push(defaultServer);
    expect(new URL(defaultServer.url).hostname).toBe("127.0.0.1");

    for (const [method, path] of [
      ["GET", "/api/network/tailscale"],
      ["POST", "/api/network/tailscale/enable"],
      ["POST", "/api/network/tailscale/pair"],
    ] as const) {
      const res = await rawHttpRequest({
        port: defaultServer.port,
        method,
        path,
        headers: { host: `127.0.0.1:${defaultServer.port}`, authorization: `Bearer ${TOKEN}` },
        body: method === "POST" ? {} : undefined,
      });
      expect(res.status, `${method} ${path}`).toBe(404);
      expect(JSON.parse(res.text)).toEqual({
        error: "feature_disabled",
        feature: "tailscaleMobile",
      });
    }

    const loopbackListener = new HttpListener(createServer(), false, "tailscale-remote");
    await expect(loopbackListener.listen(0, "0.0.0.0")).rejects.toThrow(/remoteAccess is disabled/);
    await loopbackListener.listen(0, "127.0.0.1");
    try {
      await expect(loopbackListener.rebind("0.0.0.0")).rejects.toThrow(/remoteAccess is disabled/);
      expect(loopbackListener.host).toBe("127.0.0.1");
    } finally {
      await loopbackListener.close();
    }
  });

  it("T1, T2, T3, T4, T7: enforces structural Tailscale ingress isolation, proxy-header rejection, /mcp 404, install-token rejection, and Host/Origin checks", async () => {
    const { server } = await startTailscaleServer();
    const { tsPort, exchanged } = await enableAndPair(server);
    const mobileAuth = { authorization: `Bearer ${exchanged.sessionToken}` };

    const t1 = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/api/snapshot",
      headers: {
        host: MAGIC_DNS,
        "tailscale-user-login": "owner@example.com",
        "tailscale-user-name": "Owner",
        "x-forwarded-for": "127.0.0.1",
      },
    });
    expect(t1.status).toBe(401);
    expect(JSON.parse(t1.text).error.code).toBe("sign_in_required");

    const forgedHeadersList: Record<string, string>[] = [
      { "tailscale-user-login": "owner@example.com" },
      { "x-forwarded-for": "100.64.0.5" },
      { "x-forwarded-host": MAGIC_DNS },
    ];
    for (const forged of forgedHeadersList) {
      const t2 = await rawHttpRequest({
        port: server.port,
        method: "GET",
        path: "/api/snapshot",
        headers: {
          host: `127.0.0.1:${server.port}`,
          authorization: `Bearer ${TOKEN}`,
          ...forged,
        },
      });
      expect(t2.status, JSON.stringify(forged)).toBe(403);
      expect(t2.text).toBe("Forbidden proxy header");
    }

    for (const method of ["GET", "POST"] as const) {
      for (const extraHeaders of [
        {},
        mobileAuth,
        { authorization: `Bearer ${TOKEN}` },
        { authorization: "Bearer cdm_agent" },
      ]) {
        const t3 = await rawHttpRequest({
          port: tsPort,
          method,
          path: "/mcp",
          headers: { host: MAGIC_DNS, ...extraHeaders },
        });
        expect(t3.status, `${method} ${JSON.stringify(extraHeaders)}`).toBe(404);
      }
    }
    const localMcp = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/mcp",
      headers: { host: `127.0.0.1:${server.port}` },
      body: {},
    });
    expect(localMcp.status).not.toBe(404);

    for (const [path, headers] of [
      ["/api/snapshot", { authorization: `Bearer ${TOKEN}` }],
      ["/api/snapshot", { cookie: `codeden_token_${server.port}=${TOKEN}` }],
      [`/api/snapshot?token=${TOKEN}`, {}],
    ] as const) {
      const t4 = await rawHttpRequest({
        port: tsPort,
        method: "GET",
        path,
        headers: { host: MAGIC_DNS, ...headers },
      });
      expect(t4.status, path).toBe(401);
      expect(t4.headers["set-cookie"]).toBeUndefined();
      expect(JSON.parse(t4.text).error.code).toBe("sign_in_required");
    }

    for (const badHost of [`127.0.0.1:${tsPort}`, `localhost:${tsPort}`, "evil.example"]) {
      const res = await rawHttpRequest({
        port: tsPort,
        method: "GET",
        path: "/api/snapshot",
        headers: { host: badHost, ...mobileAuth },
      });
      expect(res.status, badHost).toBe(403);
      expect(res.text).toBe("Forbidden host");
    }
    for (const badOrigin of [`http://${MAGIC_DNS}`, "null", "https://evil.example"]) {
      const res = await rawHttpRequest({
        port: tsPort,
        method: "GET",
        path: "/api/snapshot",
        headers: { host: MAGIC_DNS, origin: badOrigin, ...mobileAuth },
      });
      expect(res.status, badOrigin).toBe(403);
      expect(res.text).toBe("Forbidden origin");
    }

    const okSnap = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/api/snapshot",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN, ...mobileAuth },
    });
    expect(okSnap.status, okSnap.text).toBe(200);
  });

  it("T8 & T3-NEW-4: blocks privileged local-only APIs on Tailscale ingress and enforces read-only scope and host binding", async () => {
    const { server } = await startTailscaleServer();
    const { tsPort, exchanged: stdSession } = await enableAndPair(server, "mobile:standard");
    const stdAuth = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${stdSession.sessionToken}`,
    };

    for (const [method, path, body] of [
      ["GET", "/api/network", undefined],
      ["PUT", "/api/network", { enabled: true }],
      ["POST", "/api/network/password", { generate: true }],
      ["DELETE", "/api/network/devices", undefined],
      ["DELETE", `/api/network/devices/${stdSession.sessionId}`, undefined],
      ["POST", "/api/network/tailscale/enable", {}],
      ["POST", "/api/network/tailscale/disable", {}],
      ["POST", "/api/network/tailscale/pair", {}],
      ["POST", "/api/shutdown", {}],
      ["GET", "/api/secrets", undefined],
      ["PUT", "/api/secrets/elevenlabs.apiKey", { value: "x" }],
      ["GET", "/api/files?path=/etc/hosts", undefined],
      ["PUT", "/api/files", { path: "/tmp/pwn.txt", content: "x" }],
      ["GET", "/api/directories?path=/tmp", undefined],
      ["GET", "/api/agent-config", undefined],
      ["PUT", "/api/agent-config/file", { path: "x", content: "y" }],
      ["POST", "/api/agent-config/file", { path: "x", content: "y" }],
      ["DELETE", "/api/agent-config/file", undefined],
      ["GET", "/api/sessions/s1/agent-config", undefined],
      ["GET", "/api/sessions/s1/files", undefined],
      ["GET", "/api/setup", undefined],
      ["POST", "/api/setup/check", {}],
      ["GET", "/api/updates", undefined],
      ["POST", "/api/updates/install", {}],
      ["GET", "/api/execution", undefined],
      ["POST", "/api/projects", { path: "/tmp/repo" }],
      ["POST", "/api/projects/clone", { url: "https://example.com/a.git" }],
      ["GET", "/api/browser/state", undefined],
      ["GET", "/api/sessions/s1/browser/state", undefined],
      ["POST", "/api/sessions/s1/browser/open", {}],
      ["POST", "/api/af/project-add", { path: "/tmp/repo" }],
      ["POST", "/api/af/project-remove", { project: "p1" }],
      ["POST", "/api/af/install", { project: "p1" }],
      ["POST", "/api/af/incidents/publish", {}],
      ["POST", "/api/sessions/s-everyday/promote", { target: "project", path: "/etc" }],
      ["GET", "/ws/pty?command=id", undefined],
      ["GET", "/ws/pty/extra", undefined],
      ["GET", "/ws/terminal/s1", undefined],
      ["GET", "/ws/unknown", undefined],
    ] as const) {
      const res = await rawHttpRequest({
        port: tsPort,
        method,
        path,
        headers: stdAuth,
        body,
      });
      expect([403, 404], `${method} ${path} -> ${res.status} ${res.text}`).toContain(res.status);
    }

    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "GET",
          path: "/api/sessions/s1/browser/state",
          headers: stdAuth,
        })
      ).status,
    ).toBe(404);
    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "GET",
          path: "/api/projects",
          headers: stdAuth,
        })
      ).status,
    ).toBe(200);
    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "GET",
          path: "/api/af/diagnostics",
          headers: stdAuth,
        })
      ).status,
    ).toBe(200);

    for (const [path, body] of [
      [
        "/api/sessions",
        {
          projectId: null,
          role: "agent",
          sessionMode: "ideation",
          lens: "devils_advocate",
          purpose: "Unauthenticated idea",
        },
      ],
      ["/api/sessions/s-everyday/promote", { target: "note", title: "Stolen" }],
    ] as const) {
      const forgedEveryday = await rawHttpRequest({
        port: tsPort,
        method: "POST",
        path,
        headers: {
          host: MAGIC_DNS,
          origin: MAGIC_ORIGIN,
          "tailscale-user-login": "owner@example.com",
        },
        body,
      });
      expect(forgedEveryday.status, path).toBe(401);
    }

    const roPairRes = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/network/tailscale/pair",
      headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      body: { scope: "mobile:readonly" },
    });
    const roPair = JSON.parse(roPairRes.text) as TailscalePairResponse;
    expect(roPair.scope).toBe("mobile:readonly");

    const badEnv = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: roPair.code, deviceLabel: "Guest", env: "wrong-host-id" },
    });
    expect(badEnv.status).toBe(401);

    const roEx = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: roPair.code, deviceLabel: "Guest iPad", env: HOST_ID },
    });
    expect(roEx.status).toBe(200);
    const roSession = JSON.parse(roEx.text) as PairExchangeResponse;
    expect(roSession.scope).toBe("mobile:readonly");

    const roAuth = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${roSession.sessionToken}`,
    };
    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "GET",
          path: "/api/snapshot",
          headers: roAuth,
        })
      ).status,
    ).toBe(200);
    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "POST",
          path: "/api/auth/ws-ticket",
          headers: roAuth,
          body: {},
        })
      ).status,
    ).toBe(200);
    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "POST",
          path: "/api/sessions/nonexistent-session-id/diff",
          headers: roAuth,
          body: { kind: "session" },
        })
      ).status,
    ).toBe(404);

    for (const [method, path, body] of [
      ["POST", "/api/af/hold-global", { mode: "pause" }],
      ["PATCH", "/api/settings", {}],
      ["POST", "/api/sessions/nonexistent-session-id/diff/extra", {}],
      ["POST", "/api/sessions/nonexistent-session-id/messages", { input: { text: "hi" } }],
      ["DELETE", `/api/network/devices/${stdSession.sessionId}`, undefined],
    ] as const) {
      const denied = await rawHttpRequest({ port: tsPort, method, path, headers: roAuth, body });
      expect(denied.status, `${method} ${path}`).toBe(403);
      expect(JSON.parse(denied.text).error.code).toBe("mobile_scope_denied");
    }

    expect(
      server.tailscale.verifyBearerSession(roSession.sessionToken, "other.tail.ts.net"),
    ).toBeUndefined();
    expect(server.tailscale.verifyBearerSession(roSession.sessionToken, MAGIC_DNS)?.id).toBe(
      roSession.sessionId,
    );

    const roSignOut = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/sign-out",
      headers: roAuth,
      body: {},
    });
    expect(roSignOut.status).toBe(200);
    expect(
      (
        await rawHttpRequest({
          port: tsPort,
          method: "GET",
          path: "/api/snapshot",
          headers: roAuth,
        })
      ).status,
    ).toBe(401);
  });

  it("T9: enforces pairing single-use replay protection, 120s TTL expiry, 5-guess auto-burn, global rate limit, and zero secret logging", async () => {
    let clock = 1_700_000_000_000;
    const { server } = await startTailscaleServer({ now: () => clock });
    const { tsPort, pair } = await enableAndPair(server);

    const replay = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: pair.code, deviceLabel: "Replay", env: HOST_ID },
    });
    expect(replay.status).toBe(401);

    const pair2Res = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/network/tailscale/pair",
      headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    const pair2 = JSON.parse(pair2Res.text) as TailscalePairResponse;
    clock += 120_001;
    const expired = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: pair2.code, deviceLabel: "Late", env: HOST_ID },
    });
    expect(expired.status).toBe(401);

    clock += 61_000;
    const pair3Res = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/network/tailscale/pair",
      headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    const pair3 = JSON.parse(pair3Res.text) as TailscalePairResponse;
    const submittedGuess = "afp_wrong_secret_guess_12345";
    for (let i = 1; i <= 4; i++) {
      const bad = await rawHttpRequest({
        port: tsPort,
        method: "POST",
        path: "/api/auth/pair/exchange",
        headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
        body: { code: submittedGuess, deviceLabel: "Attacker", env: HOST_ID },
      });
      expect(bad.status, `attempt ${i}`).toBe(401);
    }
    const fifth = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: submittedGuess, deviceLabel: "Attacker", env: HOST_ID },
    });
    expect(fifth.status).toBe(410);
    expect(JSON.parse(fifth.text).error.code).toBe("pairing_code_burned");

    const realAfterBurn = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: pair3.code, deviceLabel: "Legit After Burn", env: HOST_ID },
    });
    expect([401, 410]).toContain(realAfterBurn.status);

    for (let i = 0; i < 4; i++) {
      await rawHttpRequest({
        port: tsPort,
        method: "POST",
        path: "/api/auth/pair/exchange",
        headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
        body: { code: submittedGuess, deviceLabel: "Burst", env: HOST_ID },
      });
    }
    const rateLimited = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
      body: { code: submittedGuess, deviceLabel: "Burst", env: HOST_ID },
    });
    expect(rateLimited.status).toBe(429);
    expect(rateLimited.headers["retry-after"]).toBeTruthy();

    const logContent = readFileSync(server.paths.remoteAccessLog, "utf8");
    expect(logContent).not.toContain(submittedGuess);
    expect(logContent).not.toContain(pair.code);
    expect(logContent).not.toContain(pair3.code);
    const storeFile = readFileSync(server.paths.remoteAccess, "utf8");
    expect(storeFile).not.toContain(pair.code);
    expect(storeFile).not.toContain(pair3.code);
  });

  it("T10: enforces wsTicket single-use, rejects ?token= on /ws, and closes live mobile WS within 100ms on device revocation", async () => {
    const { server } = await startTailscaleServer();
    const { tsPort, exchanged } = await enableAndPair(server);
    const mobileHeaders = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${exchanged.sessionToken}`,
    };

    const rawTokenWs = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: `/ws?token=${exchanged.sessionToken}`,
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
    });
    expect(rawTokenWs.status).toBe(401);

    const ticketRes = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/ws-ticket",
      headers: mobileHeaders,
      body: {},
    });
    expect(ticketRes.status).toBe(200);
    expect(ticketRes.headers["cache-control"]).toBe("no-store");
    const { ticket } = JSON.parse(ticketRes.text) as WsTicketResponse;
    expect(ticket.startsWith("wsk_")).toBe(true);

    const ws = new WebSocket(`ws://127.0.0.1:${tsPort}/ws?ticket=${encodeURIComponent(ticket)}`, {
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
    });
    try {
      const hello = await new Promise<{ type: string }>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error("WS hello timeout")), 5_000);
        ws.once("message", (data) => {
          clearTimeout(t);
          resolve(JSON.parse(String(data)) as { type: string });
        });
        ws.once("error", (err) => {
          clearTimeout(t);
          reject(err);
        });
      });
      expect(hello.type).toBe("hello");

      const replayStatus = await new Promise<number>((resolve, reject) => {
        const ws2 = new WebSocket(
          `ws://127.0.0.1:${tsPort}/ws?ticket=${encodeURIComponent(ticket)}`,
          {
            headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
          },
        );
        ws2.once("unexpected-response", (_req, res) => resolve(res.statusCode ?? 0));
        ws2.once("open", () => {
          ws2.close();
          reject(new Error("Replayed wsTicket should not open"));
        });
      });
      expect(replayStatus).toBe(401);

      const closePromise = new Promise<{ code: number; elapsedMs: number }>((resolve) => {
        const startedAt = Date.now();
        ws.once("close", (code) => resolve({ code, elapsedMs: Date.now() - startedAt }));
      });
      const revokeStart = Date.now();
      const delRes = await rawHttpRequest({
        port: server.port,
        method: "DELETE",
        path: `/api/network/devices/${exchanged.sessionId}`,
        headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      });
      expect(delRes.status).toBe(200);

      const closed = await closePromise;
      expect(closed.code).toBe(4001);
      expect(Date.now() - revokeStart).toBeLessThan(100);

      const afterRevoke = await rawHttpRequest({
        port: tsPort,
        method: "GET",
        path: "/api/snapshot",
        headers: mobileHeaders,
      });
      expect(afterRevoke.status).toBe(401);
    } finally {
      if (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING) {
        ws.terminate();
      }
    }
  });

  it("T11: refuses Tailscale Serve route collisions, enforces HTTPS capability, verifies teardown, and redacts raw stderr secrets", async () => {
    const foreignServeJson = JSON.stringify({
      Web: {
        [`${MAGIC_DNS}:443`]: {
          Handlers: { "/": { Proxy: "http://127.0.0.1:9999" } },
        },
      },
    });
    const collisionHarness = createFakeTailscaleHarness({
      initialServeJson: foreignServeJson,
      portAlive: true,
    });
    const { server: colServer } = await startTailscaleServer({ harness: collisionHarness });
    const colRes = await rawHttpRequest({
      port: colServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: { host: `127.0.0.1:${colServer.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    expect(colRes.status).toBe(409);
    expect(JSON.parse(colRes.text).error.code).toBe("tailscale_route_in_use");
    expect(collisionHarness.commands.some((cmd) => cmd[0] === "serve" && cmd[1] === "--bg")).toBe(
      false,
    );

    const secretStderr = "not logged in; auth key tskey-auth-SECRET-DO-NOT-LEAK rejected";
    expect(classifyTailscaleStderr(secretStderr)).toBe("not-logged-in");
    const secretHarness = createFakeTailscaleHarness({
      statusResult: { code: 1, stdout: "", stderr: secretStderr },
    });
    const { server: secServer } = await startTailscaleServer({ harness: secretHarness });
    const secRes = await rawHttpRequest({
      port: secServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: { host: `127.0.0.1:${secServer.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    expect(secRes.status).toBe(502);
    expect(JSON.parse(secRes.text).error.stderrDiagnostic).toBe("not-logged-in");
    expect(secRes.text).not.toContain("tskey-auth-SECRET-DO-NOT-LEAK");
    const secStatus = secServer.tailscale.status();
    expect(JSON.stringify(secStatus)).not.toContain("tskey-auth-SECRET-DO-NOT-LEAK");

    const httpsOffAdapter = new TailscaleServeAdapter({
      runCommand: async () => ({
        code: 0,
        stdout: JSON.stringify({
          BackendState: "Running",
          Self: { DNSName: `${MAGIC_DNS}.`, TailscaleIPs: ["100.64.1.2"], CapMap: {} },
        }),
        stderr: "",
        timedOut: false,
      }),
    });
    await expect(httpsOffAdapter.preflight()).rejects.toBeInstanceOf(
      TailscaleServeHttpsDisabledError,
    );

    const probeFailHarness = createFakeTailscaleHarness({
      probeOverride: async () => ({
        ok: true,
        body: {
          schema: 1,
          environmentId: "wrong-env",
          serverVersion: "0.0.0",
          tailscaleIngress: true,
        },
      }),
    });
    const { server: probeServer } = await startTailscaleServer({ harness: probeFailHarness });
    const probeRes = await rawHttpRequest({
      port: probeServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: { host: `127.0.0.1:${probeServer.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    expect(probeRes.status).toBe(502);
    expect(JSON.parse(probeRes.text).error.code).toBe("tailscale_probe_mismatch");
    expect(probeServer.tailscale.tsIngressPort).toBeNull();
    expect(
      probeFailHarness.commands.some((cmd) => cmd[0] === "serve" && cmd.at(-1) === "off"),
    ).toBe(true);

    const tearHarness = createFakeTailscaleHarness();
    const { server: tearServer } = await startTailscaleServer({ harness: tearHarness });
    await enableAndPair(tearServer);
    tearHarness.setForeignServeJson(foreignServeJson);
    await tearServer.tailscale.disable();
    expect(tearHarness.commands.some((cmd) => cmd[0] === "serve" && cmd.at(-1) === "off")).toBe(
      false,
    );
  });

  it("rejects cross-ingress mobile tokens on real server-network remoteGate, fails closed on missing boundHost, and blocks concurrent enable transitions", async () => {
    const dir = makeTempDir("afdesk-ts-cross-");
    const lanHost = "192.168.1.20";
    const { openDatabase } = await import("../src/db/client");
    const { EventStore } = await import("../src/events/store");
    const { ensureHome } = await import("../src/paths");
    const { resolveAfdeskFlags } = await import("../src/afdesk-flags");
    const { createServerHttpHost } = await import("../src/server-network");
    const { authRoutes } = await import("../src/routes/network");
    const { loopbackOrigins } = await import("../src/security");

    const paths = ensureHome(dir);
    const database = openDatabase(paths.db);
    const store = new EventStore(database.db);
    const flags = resolveAfdeskFlags({ remoteAccess: true, tailscaleMobile: true });
    let boundPort = 0;
    const harness = createFakeTailscaleHarness();
    const host = createServerHttpHost({
      serverOpts: {
        port: 0,
        dataDir: dir,
        token: TOKEN,
        networkInterfaces: () => ({
          "Wi-Fi": [
            {
              address: lanHost,
              family: "IPv4",
              internal: false,
              netmask: "255.255.255.0",
              mac: "00:00:00:00:00:00",
              cidr: `${lanHost}/24`,
            },
          ],
        }),
        tailscaleMobile: { adapter: harness.adapter },
      },
      flags,
      paths,
      store,
      log: () => {},
      getPort: () => boundPort,
      getBaseOrigins: () => new Set(loopbackOrigins(boundPort)),
      getHostId: () => HOST_ID,
    });
    host.app.get("/.well-known/afdesk/environment", async (c) =>
      c.json(await host.tailscale.environmentInfo()),
    );
    host.app.get("/api/snapshot", (c) => c.json({ ok: true }));
    host.app.route(
      "/api/auth",
      authRoutes({
        network: host.network,
        tailscale: host.tailscale,
        sessionCookie: host.sessionCookie,
        tokenCookie: host.tokenCookie,
        token: TOKEN,
        flags,
      }),
    );

    try {
      await host.network.setPassword({ password: "maple-river-quiet-orbit-candle" });
      boundPort = await host.listener.listen(0, "127.0.0.1");
      await host.network.setEnabled(true);

      const { token: mobileRoToken } = host.network.store.createSession({
        label: "Mobile ReadOnly",
        address: "tailscale-serve",
        scope: "mobile:readonly",
        boundHost: MAGIC_DNS,
      });
      const { token: unboundMobileToken } = host.network.store.createSession({
        label: "Unbound Mobile",
        address: "tailscale-serve",
        scope: "mobile:standard",
      });
      const { token: lanToken } = host.network.store.createSession({
        label: "Real LAN Browser",
        address: "192.168.1.99",
      });

      const remoteEnv = { incoming: { socket: { remoteAddress: "192.168.1.99" } } };
      const crossSnap = await host.app.fetch(
        new Request(`http://${lanHost}:${boundPort}/api/snapshot`, {
          headers: {
            host: `${lanHost}:${boundPort}`,
            cookie: `${host.sessionCookie()}=${mobileRoToken}`,
          },
        }),
        remoteEnv,
      );
      expect(crossSnap.status).toBe(401);

      const crossStatus = await host.app.fetch(
        new Request(`http://${lanHost}:${boundPort}/api/auth/status`, {
          headers: {
            host: `${lanHost}:${boundPort}`,
            cookie: `${host.sessionCookie()}=${mobileRoToken}`,
          },
        }),
        remoteEnv,
      );
      expect(crossStatus.status).toBe(200);
      expect(((await crossStatus.json()) as { signedIn: boolean }).signedIn).toBe(false);

      const realLanSnap = await host.app.fetch(
        new Request(`http://${lanHost}:${boundPort}/api/snapshot`, {
          headers: {
            host: `${lanHost}:${boundPort}`,
            cookie: `${host.sessionCookie()}=${lanToken}`,
          },
        }),
        remoteEnv,
      );
      expect(realLanSnap.status).toBe(200);

      await host.tailscale.enable();
      expect(host.tailscale.verifyBearerSession(unboundMobileToken, MAGIC_DNS)).toBeUndefined();
      expect(host.tailscale.verifyBearerSession(mobileRoToken, MAGIC_DNS)?.scope).toBe(
        "mobile:readonly",
      );
    } finally {
      await host.tailscale.close();
      await host.listener.close();
      host.wss.close();
      database.close();
    }

    let releasePreflight!: () => void;
    const preflightGate = new Promise<void>((resolve) => {
      releasePreflight = resolve;
    });
    const baseHarness = createFakeTailscaleHarness();
    const slowAdapter = {
      ...baseHarness.adapter,
      runCommand: async (args: readonly string[], opts: { timeoutMs: number }) => {
        if (args[0] === "status" && args[1] === "--json") {
          await preflightGate;
        }
        return baseHarness.adapter.runCommand(args, opts);
      },
    };
    const { server: raceServer } = await startTailscaleServer({
      harness: { ...baseHarness, adapter: slowAdapter },
    });
    const firstEnable = rawHttpRequest({
      port: raceServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: { host: `127.0.0.1:${raceServer.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    await new Promise((r) => setTimeout(r, 25));
    const secondEnable = await rawHttpRequest({
      port: raceServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: { host: `127.0.0.1:${raceServer.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    expect(secondEnable.status).toBe(409);
    expect(JSON.parse(secondEnable.text).error.code).toBe("tailscale_busy");

    releasePreflight();
    const firstRes = await firstEnable;
    expect(firstRes.status, firstRes.text).toBe(200);
    expect(raceServer.tailscale.enabled).toBe(true);
    expect(raceServer.tailscale.tsIngressPort).toBeGreaterThan(0);
  });

  it("retains pending serve cleanup on disableServe failure, retries cleanly, and serializes overlapping disable calls", async () => {
    let failOff = true;
    const baseFailHarness = createFakeTailscaleHarness();
    const flakyOffAdapter = {
      ...baseFailHarness.adapter,
      runCommand: async (args: readonly string[], opts: { timeoutMs: number }) => {
        if (args[0] === "serve" && args.at(-1) === "off" && failOff) {
          return { code: 1, stdout: "", stderr: "tailscaled unavailable", timedOut: false };
        }
        return baseFailHarness.adapter.runCommand(args, opts);
      },
    };
    const { server: failServer } = await startTailscaleServer({
      harness: { ...baseFailHarness, adapter: flakyOffAdapter },
    });
    const localHeaders = {
      host: `127.0.0.1:${failServer.port}`,
      authorization: `Bearer ${TOKEN}`,
    };

    const en1 = await rawHttpRequest({
      port: failServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: localHeaders,
      body: {},
    });
    expect(en1.status, en1.text).toBe(200);
    expect(baseFailHarness.getActiveServeTargetPort()).toBeGreaterThan(0);

    const disFail = await rawHttpRequest({
      port: failServer.port,
      method: "POST",
      path: "/api/network/tailscale/disable",
      headers: localHeaders,
      body: {},
    });
    expect(disFail.status, disFail.text).toBe(502);
    expect(JSON.parse(disFail.text).error.code).toBe("tailscale_disable_serve_failed");
    expect(failServer.tailscale.enabled).toBe(false);
    expect(failServer.tailscale.tsIngressPort).toBeNull();
    expect(baseFailHarness.getActiveServeTargetPort()).toBeGreaterThan(0);

    const statusAfterFail = await rawHttpRequest({
      port: failServer.port,
      method: "GET",
      path: "/api/network/tailscale",
      headers: localHeaders,
    });
    expect(statusAfterFail.status).toBe(200);
    expect((JSON.parse(statusAfterFail.text) as TailscaleStatus).lastError?.code).toBe(
      "tailscale_disable_serve_failed",
    );

    const enBlocked = await rawHttpRequest({
      port: failServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: localHeaders,
      body: {},
    });
    expect(enBlocked.status, enBlocked.text).toBe(502);
    expect(JSON.parse(enBlocked.text).error.code).toBe("tailscale_disable_serve_failed");

    failOff = false;
    const disRetry = await rawHttpRequest({
      port: failServer.port,
      method: "POST",
      path: "/api/network/tailscale/disable",
      headers: localHeaders,
      body: {},
    });
    expect(disRetry.status, disRetry.text).toBe(200);
    expect((JSON.parse(disRetry.text) as TailscaleStatus).lastError).toBeNull();
    expect(baseFailHarness.getActiveServeTargetPort()).toBeNull();

    const enRecovered = await rawHttpRequest({
      port: failServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: localHeaders,
      body: {},
    });
    expect(enRecovered.status, enRecovered.text).toBe(200);
    expect(failServer.tailscale.enabled).toBe(true);

    let releasePreflight!: () => void;
    let releaseOff!: () => void;
    let notifyOffStarted!: () => void;
    const preflightGate = new Promise<void>((resolve) => {
      releasePreflight = resolve;
    });
    const offGate = new Promise<void>((resolve) => {
      releaseOff = resolve;
    });
    const offStarted = new Promise<void>((resolve) => {
      notifyOffStarted = resolve;
    });
    let offCount = 0;
    const raceBase = createFakeTailscaleHarness();
    let gateFirstStatus = true;
    const raceAdapter = {
      ...raceBase.adapter,
      runCommand: async (args: readonly string[], opts: { timeoutMs: number }) => {
        if (args[0] === "status" && args[1] === "--json" && gateFirstStatus) {
          gateFirstStatus = false;
          await preflightGate;
        }
        if (args[0] === "serve" && args.at(-1) === "off") {
          offCount += 1;
          notifyOffStarted();
          await offGate;
        }
        return raceBase.adapter.runCommand(args, opts);
      },
    };
    const { server: queueServer } = await startTailscaleServer({
      harness: { ...raceBase, adapter: raceAdapter },
    });
    const qHeaders = {
      host: `127.0.0.1:${queueServer.port}`,
      authorization: `Bearer ${TOKEN}`,
    };

    const enableInFlight = rawHttpRequest({
      port: queueServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: qHeaders,
      body: {},
    });
    await new Promise((r) => setTimeout(r, 25));

    const disable1 = rawHttpRequest({
      port: queueServer.port,
      method: "POST",
      path: "/api/network/tailscale/disable",
      headers: qHeaders,
      body: {},
    });
    const disable2 = rawHttpRequest({
      port: queueServer.port,
      method: "POST",
      path: "/api/network/tailscale/disable",
      headers: qHeaders,
      body: {},
    });
    await new Promise((r) => setTimeout(r, 25));

    releasePreflight();
    await enableInFlight;
    await offStarted;

    const overlappingEnable = await rawHttpRequest({
      port: queueServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: qHeaders,
      body: {},
    });
    expect(overlappingEnable.status, overlappingEnable.text).toBe(409);
    expect(JSON.parse(overlappingEnable.text).error.code).toBe("tailscale_busy");
    expect(offCount).toBe(1);

    releaseOff();
    const [d1Res, d2Res] = await Promise.all([disable1, disable2]);
    expect(d1Res.status, d1Res.text).toBe(200);
    expect(d2Res.status, d2Res.text).toBe(200);
    expect(offCount).toBe(1);
    expect(raceBase.getActiveServeTargetPort()).toBeNull();

    const enableAfterQueue = await rawHttpRequest({
      port: queueServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: qHeaders,
      body: {},
    });
    expect(enableAfterQueue.status, enableAfterQueue.text).toBe(200);
    expect(queueServer.tailscale.enabled).toBe(true);

    let timeoutOffFails = true;
    const timeoutBase = createFakeTailscaleHarness();
    const timeoutAdapter = {
      ...timeoutBase.adapter,
      runCommand: async (args: readonly string[], opts: { timeoutMs: number }) => {
        if (args[0] === "serve" && args[1] === "--bg") {
          await timeoutBase.adapter.runCommand(args, opts);
          return { code: null, stdout: "", stderr: "", timedOut: true };
        }
        if (args[0] === "serve" && args.at(-1) === "off" && timeoutOffFails) {
          return { code: 1, stdout: "", stderr: "tailscaled busy", timedOut: false };
        }
        return timeoutBase.adapter.runCommand(args, opts);
      },
    };
    const { server: timeoutServer } = await startTailscaleServer({
      harness: { ...timeoutBase, adapter: timeoutAdapter },
    });
    const tHeaders = {
      host: `127.0.0.1:${timeoutServer.port}`,
      authorization: `Bearer ${TOKEN}`,
    };
    const timedOutEnable = await rawHttpRequest({
      port: timeoutServer.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: tHeaders,
      body: {},
    });
    expect(timedOutEnable.status).toBe(502);
    expect(JSON.parse(timedOutEnable.text).error.code).toBe("tailscale_serve_failed");
    expect(timeoutBase.getActiveServeTargetPort()).toBeGreaterThan(0);

    timeoutOffFails = false;
    const cleanedTimeout = await rawHttpRequest({
      port: timeoutServer.port,
      method: "POST",
      path: "/api/network/tailscale/disable",
      headers: tHeaders,
      body: {},
    });
    expect(cleanedTimeout.status, cleanedTimeout.text).toBe(200);
    expect(timeoutBase.getActiveServeTargetPort()).toBeNull();
  });

  it("persists pending serve cleanup across failed server close and drains it on restart", async () => {
    const sharedDir = makeTempDir("afdesk-ts-restart-");
    let failOff = true;
    const sharedHarness = createFakeTailscaleHarness();
    const sharedAdapter = {
      ...sharedHarness.adapter,
      runCommand: async (args: readonly string[], opts: { timeoutMs: number }) => {
        if (args[0] === "serve" && args.at(-1) === "off" && failOff) {
          return { code: 1, stdout: "", stderr: "tailscaled shutting down", timedOut: false };
        }
        return sharedHarness.adapter.runCommand(args, opts);
      },
    };

    const server1 = await startServer({
      port: 0,
      dataDir: sharedDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      hostId: HOST_ID,
      afdeskFlags: { tailscaleMobile: true, remoteAccess: false },
      tailscaleMobile: { adapter: sharedAdapter },
    });
    const enRes = await rawHttpRequest({
      port: server1.port,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: { host: `127.0.0.1:${server1.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    expect(enRes.status, enRes.text).toBe(200);
    const ownedPort = sharedHarness.getActiveServeTargetPort();
    expect(ownedPort).toBeGreaterThan(0);

    await server1.close();
    const pendingFile = server1.paths.tailscalePendingCleanup;
    expect(existsSync(pendingFile)).toBe(true);
    if (process.platform !== "win32") {
      expect(statSync(pendingFile).mode & 0o777).toBe(0o600);
    }
    expect(JSON.parse(readFileSync(pendingFile, "utf8"))).toEqual({
      magicDnsName: MAGIC_DNS,
      servePort: 443,
      targetPort: ownedPort,
    });
    expect(sharedHarness.getActiveServeTargetPort()).toBe(ownedPort);

    const server2 = await startServer({
      port: 0,
      dataDir: sharedDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      hostId: HOST_ID,
      afdeskFlags: { tailscaleMobile: true, remoteAccess: false },
      tailscaleMobile: { adapter: sharedAdapter },
    });
    activeServers.push(server2);
    expect(existsSync(pendingFile)).toBe(true);
    expect(server2.tailscale.status().lastError?.code).toBe("tailscale_disable_serve_failed");
    expect(sharedHarness.getActiveServeTargetPort()).toBe(ownedPort);
    await server2.close();
    activeServers.pop();

    failOff = false;
    const server3 = await startServer({
      port: 0,
      dataDir: sharedDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      hostId: HOST_ID,
      afdeskFlags: { tailscaleMobile: false, remoteAccess: false },
      tailscaleMobile: { adapter: sharedAdapter },
    });
    activeServers.push(server3);
    expect(existsSync(pendingFile)).toBe(false);
    expect(sharedHarness.getActiveServeTargetPort()).toBeNull();
    expect(server3.tailscale.status().lastError).toBeNull();
  });

  it("Opus55 C1/M1/L1/L2/L3: blocks /ws/pty & non-/ws upgrades, denies /api/network/devices/:id, isolates per-peer rate limits, marks route drift degraded, and requires boundHost on mintWsTicket", async () => {
    let clock = 1_700_000_000_000;
    const harness = createFakeTailscaleHarness({ portAlive: true });
    const { server } = await startTailscaleServer({ harness, now: () => clock });
    const { tsPort, exchanged: stdSession } = await enableAndPair(server, "mobile:standard");
    const stdAuth = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${stdSession.sessionToken}`,
    };

    const roPairRes = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/network/tailscale/pair",
      headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      body: { scope: "mobile:readonly" },
    });
    const roPair = JSON.parse(roPairRes.text) as TailscalePairResponse;
    const roEx = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN, "tailscale-user-login": "bob@example.com" },
      body: { code: roPair.code, deviceLabel: "Guest", env: HOST_ID },
    });
    expect(roEx.status).toBe(200);
    const roSession = JSON.parse(roEx.text) as PairExchangeResponse;
    const roAuth = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${roSession.sessionToken}`,
    };

    for (const [label, auth] of [
      ["standard", stdAuth],
      ["readonly", roAuth],
    ] as const) {
      const ptyHttp = await rawHttpRequest({
        port: tsPort,
        method: "GET",
        path: "/ws/pty?command=id",
        headers: auth,
      });
      expect(ptyHttp.status, `${label} HTTP /ws/pty`).toBe(403);
      expect(JSON.parse(ptyHttp.text).error.code).toBe("mobile_scope_denied");

      const ptyWsStatus = await new Promise<number>((resolve, reject) => {
        const ws = new WebSocket(`ws://127.0.0.1:${tsPort}/ws/pty?command=id`, {
          headers: auth,
        });
        ws.once("unexpected-response", (_req, res) => resolve(res.statusCode ?? 0));
        ws.once("open", () => {
          ws.close();
          reject(new Error(`${label} /ws/pty upgrade must be denied`));
        });
        ws.once("error", () => {});
      });
      expect(ptyWsStatus, `${label} WS /ws/pty`).toBe(403);

      const nonWsUpgrade = await rawHttpRequest({
        port: tsPort,
        method: "GET",
        path: "/api/snapshot",
        headers: { ...auth, upgrade: "websocket", connection: "Upgrade" },
      });
      expect(nonWsUpgrade.status, `${label} non-/ws upgrade`).toBe(403);
    }

    const stdGetNet = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/api/network",
      headers: stdAuth,
    });
    expect(stdGetNet.status).toBe(403);
    expect(JSON.parse(stdGetNet.text).error.code).toBe("mobile_scope_denied");

    const stdRevokeOther = await rawHttpRequest({
      port: tsPort,
      method: "DELETE",
      path: `/api/network/devices/${roSession.sessionId}`,
      headers: stdAuth,
    });
    expect(stdRevokeOther.status).toBe(403);
    expect(JSON.parse(stdRevokeOther.text).error.code).toBe("mobile_scope_denied");

    const roStillAlive = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/api/snapshot",
      headers: roAuth,
    });
    expect(roStillAlive.status).toBe(200);

    clock += 61_000;
    for (let i = 0; i < 10; i += 1) {
      await rawHttpRequest({
        port: tsPort,
        method: "POST",
        path: "/api/auth/pair/exchange",
        headers: {
          host: MAGIC_DNS,
          origin: MAGIC_ORIGIN,
          "tailscale-user-login": "noisy-peer@example.com",
        },
        body: { code: "afp_wrong_peer_burst", deviceLabel: "Noisy", env: HOST_ID },
      });
    }
    const noisyBlocked = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: {
        host: MAGIC_DNS,
        origin: MAGIC_ORIGIN,
        "tailscale-user-login": "noisy-peer@example.com",
      },
      body: { code: "afp_wrong_peer_burst", deviceLabel: "Noisy", env: HOST_ID },
    });
    expect(noisyBlocked.status).toBe(429);

    const freshPairRes = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/network/tailscale/pair",
      headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    const freshPair = JSON.parse(freshPairRes.text) as TailscalePairResponse;
    const otherPeerOk = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/pair/exchange",
      headers: {
        host: MAGIC_DNS,
        origin: MAGIC_ORIGIN,
        "tailscale-user-login": "clean-peer@example.com",
      },
      body: { code: freshPair.code, deviceLabel: "Clean Phone", env: HOST_ID },
    });
    expect(otherPeerOk.status, otherPeerOk.text).toBe(200);

    expect(() =>
      server.tailscale.mintWsTicket({
        id: stdSession.sessionId,
        scope: "mobile:standard",
        boundHost: "",
      }),
    ).toThrow(/bound host/i);

    harness.setForeignServeJson(JSON.stringify({ Web: {} }));
    await server.tailscale.checkServeHealth();
    const degradedStatus = server.tailscale.status();
    expect(degradedStatus.state).toBe("degraded");
    expect(degradedStatus.enabled).toBe(false);
    expect(degradedStatus.lastError?.code).toBe("tailscale_route_lost");

    const blockedWhileDegraded = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/api/snapshot",
      headers: stdAuth,
    });
    expect(blockedWhileDegraded.status).toBe(403);
  });
});
