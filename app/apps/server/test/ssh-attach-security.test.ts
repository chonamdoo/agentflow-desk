import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { request as httpRequest } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  HealthResponse,
  PairExchangeResponse,
  TailscalePairResponse,
  TailscaleStatus,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import WebSocket from "ws";
import { DEFAULT_AFDESK_FLAGS } from "../src/afdesk-flags";
import { DEFAULT_SSH_ATTACH_PORT, resolveSshAttachPort } from "../src/network/ssh-attach";
import type { TailscaleCommandRunner, TailscaleEnvironmentProbe } from "../src/network/tailscale";
import { type RunningServer, startServer } from "../src/server";

const TOKEN = "b".repeat(64);
const MAGIC_DNS = "vm-cd4.tail.ts.net";
const MAGIC_ORIGIN = `https://${MAGIC_DNS}`;
const HOST_ID = "01900000-0000-7000-8000-00000000cd04";
const FORWARD_PORT = 54327;
const FORWARD_HOST = `127.0.0.1:${FORWARD_PORT}`;
const FORWARD_ORIGIN = `http://${FORWARD_HOST}`;

const tempDirs: string[] = [];
const activeServers: RunningServer[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function writeModeFile(dir: string, mode: "normal" | "boot-hold" = "normal"): string {
  const modeFile = join(dir, "mode");
  writeFileSync(modeFile, `${mode}\n`, "utf8");
  return modeFile;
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

function createFakeTailscaleHarness() {
  let activeServeTargetPort: number | null = null;
  const runCommand: TailscaleCommandRunner = async (args) => {
    if (args[0] === "status" && args[1] === "--json") {
      return {
        code: 0,
        stdout: JSON.stringify({
          BackendState: "Running",
          Self: {
            DNSName: `${MAGIC_DNS}.`,
            TailscaleIPs: ["100.64.10.21"],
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
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    }
    if (args[0] === "serve" && args[1] === "--bg") {
      const targetArg = args[3] ?? "";
      const portMatch = /:(\d+)$/.exec(targetArg);
      activeServeTargetPort = portMatch ? Number(portMatch[1]) : null;
      return { code: 0, stdout: "Available within your tailnet\n", stderr: "", timedOut: false };
    }
    if (args[0] === "serve" && args.at(-1) === "off") {
      activeServeTargetPort = null;
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    }
    return { code: 1, stdout: "", stderr: "unknown", timedOut: false };
  };
  const probeEnvironment: TailscaleEnvironmentProbe = async () => {
    if (activeServeTargetPort === null) return { ok: false };
    const res = await rawHttpRequest({
      port: activeServeTargetPort,
      method: "GET",
      path: "/.well-known/afdesk/environment",
      headers: { host: MAGIC_DNS },
    });
    if (res.status !== 200) return { ok: false };
    return { ok: true, body: JSON.parse(res.text) };
  };
  return {
    adapter: {
      runCommand,
      probeEnvironment,
      probeLoopbackPort: async () => false,
    },
  };
}

function extractCookiePair(
  setCookieHeader: string | string[] | undefined,
  name: string,
): { pair: string; raw: string } {
  const list = Array.isArray(setCookieHeader)
    ? setCookieHeader
    : setCookieHeader
      ? [setCookieHeader]
      : [];
  const raw = list.find((entry) => entry.startsWith(`${name}=`));
  if (!raw) {
    throw new Error(`Missing Set-Cookie ${name} in ${JSON.stringify(list)}`);
  }
  const pair = raw.split(";")[0] ?? "";
  return { pair, raw };
}

async function startHeadlessServer(
  opts: {
    mode?: "normal" | "boot-hold";
    headlessHost?: boolean;
    tailscaleMobile?: boolean;
    now?: () => number;
    sshAttachPort?: number;
  } = {},
) {
  const dir = makeTempDir("afdesk-cd4-ssh-");
  const modeFile = writeModeFile(dir, opts.mode ?? "normal");
  const harness = createFakeTailscaleHarness();
  const server = await startServer({
    port: 0,
    dataDir: join(dir, "home"),
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    userHome: dir,
    hostId: HOST_ID,
    afdeskFlags: {
      headlessHost: opts.headlessHost ?? true,
      tailscaleMobile: opts.tailscaleMobile ?? true,
      remoteAccess: false,
    },
    host: { modeFile },
    sshAttach: {
      port: opts.sshAttachPort ?? 0,
      now: opts.now,
    },
    tailscaleMobile: {
      adapter: harness.adapter,
      now: opts.now,
    },
  });
  activeServers.push(server);
  return { server, dir, modeFile, harness };
}

async function issueAndExchangeDesktopAttach(
  server: RunningServer,
  opts: {
    forwardHost?: string;
    forwardOrigin?: string;
    deviceLabel?: string;
  } = {},
) {
  const attachPort = server.sshAttachPort;
  expect(attachPort).toBeTypeOf("number");
  expect(attachPort).toBeGreaterThan(0);

  const issueRes = await rawHttpRequest({
    port: server.port,
    method: "POST",
    path: "/api/auth/device/issue",
    headers: {
      host: `127.0.0.1:${server.port}`,
      authorization: `Bearer ${TOKEN}`,
    },
    body: { scope: "desktop:attach" },
  });
  expect(issueRes.status, issueRes.text).toBe(200);
  expect(issueRes.headers["cache-control"]).toContain("no-store");
  expect(issueRes.text).not.toContain(TOKEN);
  const issued = JSON.parse(issueRes.text) as {
    code: string;
    instanceId: string;
    version: string;
    expiresAt: string;
  };
  expect(issued.code.length).toBeGreaterThan(16);
  expect(issued.instanceId).toBe(server.instanceId);

  const forwardHost = opts.forwardHost ?? FORWARD_HOST;
  const forwardOrigin = opts.forwardOrigin ?? FORWARD_ORIGIN;

  const healthRes = await rawHttpRequest({
    port: attachPort as number,
    method: "GET",
    path: "/api/health",
    headers: { host: forwardHost, origin: forwardOrigin },
  });
  expect(healthRes.status, healthRes.text).toBe(200);
  const health = JSON.parse(healthRes.text) as HealthResponse;
  expect(health.instanceId).toBe(issued.instanceId);
  expect(health.version).toBe(issued.version);

  const exchangeRes = await rawHttpRequest({
    port: attachPort as number,
    method: "POST",
    path: "/api/auth/device/exchange",
    headers: { host: forwardHost, origin: forwardOrigin },
    body: {
      code: issued.code,
      deviceLabel: opts.deviceLabel ?? "MacBook Pro Desktop",
      instanceId: health.instanceId,
    },
  });
  expect(exchangeRes.status, exchangeRes.text).toBe(200);
  expect(exchangeRes.headers["cache-control"]).toContain("no-store");
  const { pair: cookiePair, raw: rawCookie } = extractCookiePair(
    exchangeRes.headers["set-cookie"],
    "codeden_attach_4327",
  );
  expect(rawCookie).toContain("HttpOnly");
  expect(rawCookie).toContain("SameSite=Strict");
  expect(rawCookie).toContain("Path=/");
  expect(rawCookie).toContain("Max-Age=43200");

  const exchanged = JSON.parse(exchangeRes.text) as {
    sessionId: string;
    scope: string;
    boundOrigin: string;
    expiresAt: string;
    instanceId: string;
    serverVersion: string;
  };
  expect(exchanged.scope).toBe("desktop:attach");
  expect(exchanged.boundOrigin).toBe(forwardOrigin);
  expect(exchanged.instanceId).toBe(server.instanceId);

  return {
    attachPort: attachPort as number,
    issued,
    exchanged,
    cookiePair,
    authHeaders: {
      host: forwardHost,
      origin: forwardOrigin,
      cookie: cookiePair,
    },
  };
}

async function enableTailscaleAndPair(
  server: RunningServer,
  scope: "mobile:standard" | "mobile:readonly" | "qa:node" = "mobile:standard",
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
  const tsPort = tsStatus.tsIngressPort as number;

  const pairRes = await rawHttpRequest({
    port: server.port,
    method: "POST",
    path: "/api/network/tailscale/pair",
    headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
    body: { scope },
  });
  expect(pairRes.status, pairRes.text).toBe(200);
  const pair = JSON.parse(pairRes.text) as TailscalePairResponse;

  const exRes = await rawHttpRequest({
    port: tsPort,
    method: "POST",
    path: "/api/auth/pair/exchange",
    headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
    body: { code: pair.code, deviceLabel: `Device (${scope})`, env: HOST_ID },
  });
  expect(exRes.status, exRes.text).toBe(200);
  const exchanged = JSON.parse(exRes.text) as PairExchangeResponse;
  return { tsPort, exchanged };
}

describe("CD-4 ssh-attach ingress, desktop:attach sessions, and per-ingress security gate", () => {
  it("opens ssh-attach listener ONLY when headlessHost=true and keeps remoteAccess=false", async () => {
    expect(DEFAULT_AFDESK_FLAGS.headlessHost).toBe(false);
    expect(DEFAULT_AFDESK_FLAGS.remoteAccess).toBe(false);
    expect(DEFAULT_SSH_ATTACH_PORT).toBe(4327);
    expect(resolveSshAttachPort({ port: 4317 }, {})).toBe(4327);
    expect(resolveSshAttachPort({ port: 4317, sshAttach: { port: 4427 } }, {})).toBe(4427);
    expect(resolveSshAttachPort({ port: 0 }, {})).toBe(0);

    const { server: nonHeadless } = await startHeadlessServer({ headlessHost: false });
    expect(nonHeadless.sshAttachPort).toBeNull();
    expect(new URL(nonHeadless.url).hostname).toBe("127.0.0.1");

    const { server: headless } = await startHeadlessServer({ headlessHost: true });
    expect(headless.sshAttachPort).toBeGreaterThan(0);
    expect(headless.sshAttachPort).not.toBe(headless.port);
    expect(headless.network.enabled).toBe(false);
  });

  it("validates end-to-end desktop:attach flow: local issue -> health instanceId -> ssh-attach exchange -> authenticated API/WS, Tailscale ops, /api/host/*, /api/qa/*, device revoke", async () => {
    const { server } = await startHeadlessServer({ mode: "boot-hold" });
    const { attachPort, exchanged, authHeaders } = await issueAndExchangeDesktopAttach(server);

    const uiRes = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/",
      headers: authHeaders,
    });
    expect(uiRes.status).toBe(200);

    const snapRes = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/snapshot",
      headers: authHeaders,
    });
    expect(snapRes.status, snapRes.text).toBe(200);

    const hostStatusRes = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/host/status",
      headers: authHeaders,
    });
    expect(hostStatusRes.status, hostStatusRes.text).toBe(200);
    expect(JSON.parse(hostStatusRes.text)).toMatchObject({
      mode: "boot-hold",
      instanceId: server.instanceId,
    });

    const qaListRes = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/qa/requests",
      headers: authHeaders,
    });
    expect(qaListRes.status, qaListRes.text).toBe(200);

    const tsEnableRes = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: authHeaders,
      body: {},
    });
    expect(tsEnableRes.status, tsEnableRes.text).toBe(200);

    const tsPairRes = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/network/tailscale/pair",
      headers: authHeaders,
      body: { scope: "mobile:standard" },
    });
    expect(tsPairRes.status, tsPairRes.text).toBe(200);

    const devicesRes = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/network",
      headers: authHeaders,
    });
    expect(devicesRes.status, devicesRes.text).toBe(200);
    const networkBody = JSON.parse(devicesRes.text) as {
      devices: Array<{ id: string; current: boolean }>;
    };
    expect(networkBody.devices.some((d) => d.id === exchanged.sessionId && d.current)).toBe(true);

    const ws = new WebSocket(`ws://127.0.0.1:${attachPort}/ws`, {
      headers: authHeaders,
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

      ws.send(JSON.stringify({ type: "ping", id: "cd4-ping-1" }));
      const pong = await new Promise<{ type: string; id?: string }>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error("WS pong timeout")), 5_000);
        const onMsg = (data: WebSocket.RawData) => {
          const parsed = JSON.parse(String(data)) as { type: string; id?: string };
          if (parsed.type === "pong") {
            clearTimeout(t);
            ws.off("message", onMsg);
            resolve(parsed);
          }
        };
        ws.on("message", onMsg);
      });
      expect(pong).toEqual({ type: "pong", id: "cd4-ping-1" });

      const wsClosedPromise = new Promise<number>((resolve) => {
        ws.once("close", (code) => resolve(code));
      });

      const revokeRes = await rawHttpRequest({
        port: server.port,
        method: "DELETE",
        path: `/api/network/devices/${exchanged.sessionId}`,
        headers: {
          host: `127.0.0.1:${server.port}`,
          authorization: `Bearer ${TOKEN}`,
        },
      });
      expect(revokeRes.status, revokeRes.text).toBe(200);

      const closeCode = await wsClosedPromise;
      expect(closeCode).toBe(4001);
    } finally {
      ws.close();
    }

    const afterRevoke = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/snapshot",
      headers: authHeaders,
    });
    expect(afterRevoke.status).toBe(401);
  });

  it("rejects install token (401), denied paths (404), code reuse/expiry (401), wrong/missing Origin (403), and wrong instanceId (401/409) on ssh-attach", async () => {
    let clock = 1_700_000_000_000;
    const { server } = await startHeadlessServer({ now: () => clock });
    const { attachPort, issued, authHeaders } = await issueAndExchangeDesktopAttach(server);

    for (const [path, headers] of [
      [
        "/api/snapshot",
        { host: FORWARD_HOST, origin: FORWARD_ORIGIN, authorization: `Bearer ${TOKEN}` },
      ],
      [
        "/api/snapshot",
        {
          host: FORWARD_HOST,
          origin: FORWARD_ORIGIN,
          cookie: `codeden_token_${server.port}=${TOKEN}`,
        },
      ],
      [`/api/snapshot?token=${TOKEN}`, { host: FORWARD_HOST, origin: FORWARD_ORIGIN }],
    ] as const) {
      const res = await rawHttpRequest({
        port: attachPort,
        method: "GET",
        path,
        headers,
      });
      expect(res.status, `install token on ${path}`).toBe(401);
      expect(res.headers["set-cookie"]).toBeUndefined();
    }

    for (const [method, path, body] of [
      ["GET", "/mcp", undefined],
      ["POST", "/mcp", {}],
      ["POST", "/mcp/extra", {}],
      ["GET", "/runner", undefined],
      ["POST", "/runner", {}],
      ["POST", "/api/shutdown", {}],
      ["GET", "/api/secrets", undefined],
      ["PUT", "/api/secrets/elevenlabs.apiKey", { value: "x" }],
      ["PUT", "/api/network", { enabled: true }],
      ["POST", "/api/network/password", { generate: true }],
      ["GET", "/api/files?path=/etc/hosts", undefined],
      ["PUT", "/api/files", { path: "/tmp/x", content: "y" }],
      ["GET", "/api/directories?path=/tmp", undefined],
      ["GET", "/api/fs/list?path=/tmp", undefined],
    ] as const) {
      const res = await rawHttpRequest({
        port: attachPort,
        method,
        path,
        headers: authHeaders,
        body,
      });
      expect(res.status, `ssh-attach denied ${method} ${path}`).toBe(404);
    }

    const issueViaAttach = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/issue",
      headers: authHeaders,
      body: { scope: "desktop:attach" },
    });
    expect([403, 404]).toContain(issueViaAttach.status);

    const exchangeViaLocal = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: {
        host: `127.0.0.1:${server.port}`,
        origin: `http://127.0.0.1:${server.port}`,
        authorization: `Bearer ${TOKEN}`,
      },
      body: { code: issued.code, deviceLabel: "Local" },
    });
    expect(exchangeViaLocal.status).toBe(403);

    const replay = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: { host: FORWARD_HOST, origin: FORWARD_ORIGIN },
      body: { code: issued.code, deviceLabel: "Replay", instanceId: server.instanceId },
    });
    expect(replay.status).toBe(401);

    const missingOriginExchange = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: { host: FORWARD_HOST },
      body: { code: issued.code, deviceLabel: "NoOrigin" },
    });
    expect(missingOriginExchange.status).toBe(403);

    const badOriginExchange = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: { host: FORWARD_HOST, origin: "http://evil.example:54327" },
      body: { code: issued.code, deviceLabel: "BadOrigin" },
    });
    expect(badOriginExchange.status).toBe(403);

    const issue2Res = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/api/auth/device/issue",
      headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
      body: { scope: "desktop:attach" },
    });
    const issued2 = JSON.parse(issue2Res.text) as { code: string };

    const wrongInstance = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: { host: FORWARD_HOST, origin: FORWARD_ORIGIN },
      body: { code: issued2.code, instanceId: "wrong-instance-id" },
    });
    expect([401, 409]).toContain(wrongInstance.status);

    clock += 120_001;
    const expired = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: { host: FORWARD_HOST, origin: FORWARD_ORIGIN },
      body: { code: issued2.code, instanceId: server.instanceId },
    });
    expect(expired.status).toBe(401);

    const wrongOriginHttp = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/snapshot",
      headers: {
        ...authHeaders,
        origin: "http://127.0.0.1:59999",
      },
    });
    expect(wrongOriginHttp.status).toBe(403);

    const wrongOriginWsStatus = await new Promise<number>((resolve, reject) => {
      const ws = new WebSocket(`ws://127.0.0.1:${attachPort}/ws`, {
        headers: {
          ...authHeaders,
          origin: "http://127.0.0.1:59999",
        },
      });
      ws.once("unexpected-response", (_req, res) => {
        resolve(res.statusCode ?? 0);
      });
      ws.once("open", () => {
        ws.close();
        reject(new Error("Expected WS upgrade with mismatched Origin to fail"));
      });
      ws.once("error", () => {});
    });
    expect(wrongOriginWsStatus).toBe(403);

    const wrongOriginPtyStatus = await new Promise<number>((resolve, reject) => {
      const ws = new WebSocket(`ws://127.0.0.1:${attachPort}/ws/pty`, {
        headers: {
          ...authHeaders,
          origin: "http://127.0.0.1:59999",
        },
      });
      ws.once("unexpected-response", (_req, res) => {
        resolve(res.statusCode ?? 0);
      });
      ws.once("open", () => {
        ws.close();
        reject(new Error("Expected /ws/pty upgrade with mismatched Origin to fail"));
      });
      ws.once("error", () => {});
    });
    expect(wrongOriginPtyStatus).toBe(403);

    const validPtyStatus = await new Promise<number>((resolve) => {
      const ws = new WebSocket(`ws://127.0.0.1:${attachPort}/ws/pty`, {
        headers: authHeaders,
      });
      ws.once("open", () => {
        ws.close();
        resolve(101);
      });
      ws.once("unexpected-response", (_req, res) => {
        resolve(res.statusCode ?? 0);
      });
      ws.once("error", () => {});
    });
    expect(validPtyStatus).not.toBe(401);
    expect(validPtyStatus).not.toBe(403);
    expect(validPtyStatus).not.toBe(404);

    clock += 61_000;
    for (let i = 0; i < 10; i++) {
      await rawHttpRequest({
        port: attachPort,
        method: "POST",
        path: "/api/auth/device/exchange",
        headers: { host: FORWARD_HOST, origin: FORWARD_ORIGIN },
        body: { code: "afd_invalid_guess_secret", instanceId: server.instanceId },
      });
    }
    const rateLimited = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: { host: FORWARD_HOST, origin: FORWARD_ORIGIN },
      body: { code: "afd_invalid_guess_secret", instanceId: server.instanceId },
    });
    expect(rateLimited.status).toBe(429);
    expect(rateLimited.headers["retry-after"]).toBeTruthy();

    const storeText = readFileSync(server.paths.remoteAccess, "utf8");
    expect(storeText).not.toContain(issued.code);
    expect(storeText).not.toContain(TOKEN);
  });

  it("tests /mcp, /runner, and PUT /api/network across ALL 3 ingresses (local, ssh-attach, tailscale-remote) and enforces qa:node isolation", async () => {
    const { server } = await startHeadlessServer();
    const { attachPort, authHeaders: attachHeaders } = await issueAndExchangeDesktopAttach(server);
    const { tsPort, exchanged: mobileSession } = await enableTailscaleAndPair(
      server,
      "mobile:standard",
    );
    const { exchanged: qaNodeSession } = await enableTailscaleAndPair(server, "qa:node");

    const localHeaders = {
      host: `127.0.0.1:${server.port}`,
      authorization: `Bearer ${TOKEN}`,
    };
    const tsMobileHeaders = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${mobileSession.sessionToken}`,
    };
    const tsQaNodeHeaders = {
      host: MAGIC_DNS,
      origin: MAGIC_ORIGIN,
      authorization: `Bearer ${qaNodeSession.sessionToken}`,
    };

    const localMcp = await rawHttpRequest({
      port: server.port,
      method: "POST",
      path: "/mcp",
      headers: localHeaders,
      body: {},
    });
    expect(localMcp.status).not.toBe(404);

    const attachMcp = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/mcp",
      headers: attachHeaders,
      body: {},
    });
    expect(attachMcp.status).toBe(404);

    const tsMcp = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/mcp",
      headers: tsMobileHeaders,
      body: {},
    });
    expect(tsMcp.status).toBe(404);

    const localRunnerNoAuth = await rawHttpRequest({
      port: server.port,
      method: "GET",
      path: "/runner",
      headers: { host: `127.0.0.1:${server.port}` },
    });
    expect(localRunnerNoAuth.status).toBe(401);

    const attachRunner = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/runner",
      headers: attachHeaders,
    });
    expect(attachRunner.status).toBe(404);

    const tsRunner = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/runner",
      headers: tsMobileHeaders,
    });
    expect(tsRunner.status).toBe(404);

    const localPutNetwork = await rawHttpRequest({
      port: server.port,
      method: "PUT",
      path: "/api/network",
      headers: localHeaders,
      body: { enabled: true },
    });
    expect(localPutNetwork.status).toBe(404);
    expect(JSON.parse(localPutNetwork.text)).toEqual({
      error: "feature_disabled",
      feature: "remoteAccess",
    });

    const attachPutNetwork = await rawHttpRequest({
      port: attachPort,
      method: "PUT",
      path: "/api/network",
      headers: attachHeaders,
      body: { enabled: true },
    });
    expect(attachPutNetwork.status).toBe(404);

    const tsPutNetwork = await rawHttpRequest({
      port: tsPort,
      method: "PUT",
      path: "/api/network",
      headers: tsMobileHeaders,
      body: { enabled: true },
    });
    expect(tsPutNetwork.status).toBe(403);

    const tsDeviceIssue = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/device/issue",
      headers: tsMobileHeaders,
      body: { scope: "desktop:attach" },
    });
    expect([403, 404]).toContain(tsDeviceIssue.status);

    const tsDeviceExchange = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/auth/device/exchange",
      headers: tsMobileHeaders,
      body: { code: "afd_any" },
    });
    expect(tsDeviceExchange.status).toBe(403);

    const qaHealth = await rawHttpRequest({
      port: tsPort,
      method: "GET",
      path: "/api/health",
      headers: tsQaNodeHeaders,
    });
    expect(qaHealth.status).toBe(200);

    for (const [method, path, body] of [
      ["POST", "/api/auth/ws-ticket", {}],
      ["GET", "/api/snapshot", undefined],
      ["GET", "/api/af/state", undefined],
      ["GET", "/api/qa/requests", undefined],
      ["GET", "/api/harness-progress", undefined],
      ["GET", "/api/host/status", undefined],
    ] as const) {
      const denied = await rawHttpRequest({
        port: tsPort,
        method,
        path,
        headers: tsQaNodeHeaders,
        body,
      });
      expect(denied.status, `qa:node denied ${method} ${path}`).toBe(403);
      expect(JSON.parse(denied.text).error.code).toBe("mobile_scope_denied");
    }

    const mobileToQaNode = await rawHttpRequest({
      port: tsPort,
      method: "POST",
      path: "/api/qa-node/claim",
      headers: tsMobileHeaders,
      body: {},
    });
    expect(mobileToQaNode.status).toBe(403);
  });

  it("allows authenticated desktop:attach origin on forwarded port for GET and POST /api/network/mobile-pair", async () => {
    const { server } = await startHeadlessServer();
    const attachPort = server.sshAttachPort as number;
    const { cookiePair } = await issueAndExchangeDesktopAttach(server);

    const getRes = await rawHttpRequest({
      port: attachPort,
      method: "GET",
      path: "/api/network/mobile-pair",
      headers: {
        host: FORWARD_HOST,
        origin: FORWARD_ORIGIN,
        cookie: cookiePair,
      },
    });
    expect(getRes.status, getRes.text).toBe(200);
    expect(getRes.headers["access-control-allow-origin"]).toBe(FORWARD_ORIGIN);

    const enableRes = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/network/tailscale/enable",
      headers: {
        host: FORWARD_HOST,
        origin: FORWARD_ORIGIN,
        cookie: cookiePair,
      },
      body: {},
    });
    expect(enableRes.status, enableRes.text).toBe(200);

    const postRes = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/network/mobile-pair",
      headers: {
        host: FORWARD_HOST,
        origin: FORWARD_ORIGIN,
        cookie: cookiePair,
      },
      body: { scope: "mobile:standard" },
    });
    expect(postRes.status, postRes.text).toBe(200);
    expect(postRes.headers["access-control-allow-origin"]).toBe(FORWARD_ORIGIN);

    const wrongOriginRes = await rawHttpRequest({
      port: attachPort,
      method: "POST",
      path: "/api/network/mobile-pair",
      headers: {
        host: FORWARD_HOST,
        origin: "http://127.0.0.1:59999",
        cookie: cookiePair,
      },
      body: { scope: "mobile:standard" },
    });
    expect(wrongOriginRes.status).toBe(403);
  });
});
