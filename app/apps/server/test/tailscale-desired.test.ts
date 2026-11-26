import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { request as httpRequest } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  PairExchangeResponse,
  TailscalePairResponse,
  TailscaleStatus,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import type { TailscaleCommandRunner, TailscaleEnvironmentProbe } from "../src/network/tailscale";
import { type RunningServer, startServer } from "../src/server";

const TOKEN = "c".repeat(64);
const MAGIC_DNS = "vm-serve.tail.ts.net";
const MAGIC_ORIGIN = `https://${MAGIC_DNS}`;
const HOST_ID = "01900000-0000-7000-8000-00000000cd44";

const tempDirs: string[] = [];
const activeServers: RunningServer[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function writeModeFile(dir: string, mode: "normal" | "boot-hold"): string {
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
  const commands: string[][] = [];
  let activeServeTargetPort: number | null = null;

  const runCommand: TailscaleCommandRunner = async (args) => {
    commands.push([...args]);
    if (args[0] === "status" && args[1] === "--json") {
      return {
        code: 0,
        stdout: JSON.stringify({
          BackendState: "Running",
          Self: {
            DNSName: `${MAGIC_DNS}.`,
            TailscaleIPs: ["100.64.20.30"],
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
    commands,
    getActiveServeTargetPort: () => activeServeTargetPort,
    setStaleServeTargetPort: (port: number) => {
      activeServeTargetPort = port;
    },
    adapter: {
      runCommand,
      probeEnvironment,
      probeLoopbackPort: async () => false,
    },
  };
}

async function bootHeadlessServer(opts: {
  homeDir: string;
  modeFile: string;
  harness: ReturnType<typeof createFakeTailscaleHarness>;
  headlessHost?: boolean;
  tailscaleMobile?: boolean;
}) {
  const server = await startServer({
    port: 0,
    dataDir: opts.homeDir,
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    userHome: opts.homeDir,
    hostId: HOST_ID,
    afdeskFlags: {
      headlessHost: opts.headlessHost ?? true,
      tailscaleMobile: opts.tailscaleMobile ?? true,
      remoteAccess: false,
    },
    host: { modeFile: opts.modeFile },
    sshAttach: { port: 0 },
    tailscaleMobile: {
      adapter: opts.harness.adapter,
    },
  });
  activeServers.push(server);
  return server;
}

async function enableAndPairPhone(server: RunningServer) {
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

  const pairRes = await rawHttpRequest({
    port: server.port,
    method: "POST",
    path: "/api/network/tailscale/pair",
    headers: { host: `127.0.0.1:${server.port}`, authorization: `Bearer ${TOKEN}` },
    body: { scope: "mobile:standard" },
  });
  expect(pairRes.status, pairRes.text).toBe(200);
  const pair = JSON.parse(pairRes.text) as TailscalePairResponse;

  const exRes = await rawHttpRequest({
    port: tsStatus.tsIngressPort as number,
    method: "POST",
    path: "/api/auth/pair/exchange",
    headers: { host: MAGIC_DNS, origin: MAGIC_ORIGIN },
    body: { code: pair.code, deviceLabel: "Owner iPhone", env: HOST_ID },
  });
  expect(exRes.status, exRes.text).toBe(200);
  const exchanged = JSON.parse(exRes.text) as PairExchangeResponse;
  return { tsStatus, exchanged };
}

describe("CD-4 Tailscale Serve desired-state persistence and auto-restore (§3.4)", () => {
  it("persists desired=true across restart in headlessHost normal and boot-hold modes so existing phone bearer sessions keep passing (200)", async () => {
    const dir = makeTempDir("afdesk-cd4-desired-");
    const homeDir = join(dir, "home");
    const modeFile = writeModeFile(dir, "normal");
    const harness = createFakeTailscaleHarness();

    const server1 = await bootHeadlessServer({ homeDir, modeFile, harness });
    const { exchanged } = await enableAndPairPhone(server1);

    const beforeRestart = await rawHttpRequest({
      port: server1.tailscale.tsIngressPort as number,
      method: "GET",
      path: "/api/snapshot",
      headers: {
        host: MAGIC_DNS,
        origin: MAGIC_ORIGIN,
        authorization: `Bearer ${exchanged.sessionToken}`,
      },
    });
    expect(beforeRestart.status).toBe(200);

    expect(existsSync(server1.paths.tailscaleServeDesired)).toBe(true);
    expect(JSON.parse(readFileSync(server1.paths.tailscaleServeDesired, "utf8"))).toMatchObject({
      desired: true,
      servePort: 443,
    });

    await server1.close();
    activeServers.pop();
    expect(harness.getActiveServeTargetPort()).toBeNull();

    const server2 = await bootHeadlessServer({ homeDir, modeFile, harness });
    const afterNormalRestart = await rawHttpRequest({
      port: server2.tailscale.tsIngressPort ?? server2.port,
      method: "GET",
      path: "/api/snapshot",
      headers: {
        host: server2.tailscale.tsIngressPort ? MAGIC_DNS : `127.0.0.1:${server2.port}`,
        origin: server2.tailscale.tsIngressPort ? MAGIC_ORIGIN : `http://127.0.0.1:${server2.port}`,
        authorization: `Bearer ${exchanged.sessionToken}`,
      },
    });
    expect(afterNormalRestart.status, afterNormalRestart.text).toBe(200);
    expect(server2.tailscale.enabled).toBe(true);
    expect(server2.tailscale.tsIngressPort).toBeGreaterThan(0);
    expect(server2.tailscale.verifyBearerSession(exchanged.sessionToken, MAGIC_DNS)?.id).toBe(
      exchanged.sessionId,
    );

    await server2.close();
    activeServers.pop();

    writeModeFile(dir, "boot-hold");
    const server3 = await bootHeadlessServer({ homeDir, modeFile, harness });
    expect(server3.hostMode).toBe("boot-hold");
    const afterBootHoldRestart = await rawHttpRequest({
      port: server3.tailscale.tsIngressPort ?? server3.port,
      method: "GET",
      path: "/api/snapshot",
      headers: {
        host: server3.tailscale.tsIngressPort ? MAGIC_DNS : `127.0.0.1:${server3.port}`,
        origin: server3.tailscale.tsIngressPort ? MAGIC_ORIGIN : `http://127.0.0.1:${server3.port}`,
        authorization: `Bearer ${exchanged.sessionToken}`,
      },
    });
    expect(afterBootHoldRestart.status, afterBootHoldRestart.text).toBe(200);
    expect(server3.tailscale.enabled).toBe(true);
    expect(server3.tailscale.tsIngressPort).toBeGreaterThan(0);
  });

  it("runs recoverPendingCleanup BEFORE auto-restoring desired Serve on restart", async () => {
    const dir = makeTempDir("afdesk-cd4-pending-");
    const homeDir = join(dir, "home");
    const modeFile = writeModeFile(dir, "normal");
    const harness = createFakeTailscaleHarness();

    const server1 = await bootHeadlessServer({ homeDir, modeFile, harness });
    const { exchanged } = await enableAndPairPhone(server1);
    await server1.close();
    activeServers.pop();

    harness.setStaleServeTargetPort(49999);
    writeFileSync(
      server1.paths.tailscalePendingCleanup,
      JSON.stringify({ magicDnsName: MAGIC_DNS, servePort: 443, targetPort: 49999 }),
      "utf8",
    );
    harness.commands.length = 0;

    const server2 = await bootHeadlessServer({ homeDir, modeFile, harness });
    expect(server2.tailscale.enabled).toBe(true);

    const offIdx = harness.commands.findIndex((cmd) => cmd[0] === "serve" && cmd.at(-1) === "off");
    const bgIdx = harness.commands.findIndex((cmd) => cmd[0] === "serve" && cmd[1] === "--bg");
    expect(offIdx).toBeGreaterThanOrEqual(0);
    expect(bgIdx).toBeGreaterThan(offIdx);

    const snap = await rawHttpRequest({
      port: server2.tailscale.tsIngressPort as number,
      method: "GET",
      path: "/api/snapshot",
      headers: {
        host: MAGIC_DNS,
        origin: MAGIC_ORIGIN,
        authorization: `Bearer ${exchanged.sessionToken}`,
      },
    });
    expect(snap.status).toBe(200);
  });

  it("clears desired=false on explicit /api/network/tailscale/disable and does NOT auto-restore on restart", async () => {
    const dir = makeTempDir("afdesk-cd4-disable-");
    const homeDir = join(dir, "home");
    const modeFile = writeModeFile(dir, "normal");
    const harness = createFakeTailscaleHarness();

    const server1 = await bootHeadlessServer({ homeDir, modeFile, harness });
    const { exchanged } = await enableAndPairPhone(server1);

    const disableRes = await rawHttpRequest({
      port: server1.port,
      method: "POST",
      path: "/api/network/tailscale/disable",
      headers: { host: `127.0.0.1:${server1.port}`, authorization: `Bearer ${TOKEN}` },
      body: {},
    });
    expect(disableRes.status, disableRes.text).toBe(200);
    expect(JSON.parse(readFileSync(server1.paths.tailscaleServeDesired, "utf8"))).toMatchObject({
      desired: false,
    });

    await server1.close();
    activeServers.pop();

    const server2 = await bootHeadlessServer({ homeDir, modeFile, harness });
    expect(server2.tailscale.enabled).toBe(false);
    expect(server2.tailscale.tsIngressPort).toBeNull();
    expect(
      server2.tailscale.verifyBearerSession(exchanged.sessionToken, MAGIC_DNS),
    ).toBeUndefined();
  });

  it("does NOT auto-restore Serve when headlessHost=false", async () => {
    const dir = makeTempDir("afdesk-cd4-non-headless-");
    const homeDir = join(dir, "home");
    const modeFile = writeModeFile(dir, "normal");
    const harness = createFakeTailscaleHarness();

    const server1 = await bootHeadlessServer({ homeDir, modeFile, harness, headlessHost: true });
    await enableAndPairPhone(server1);
    await server1.close();
    activeServers.pop();

    const server2 = await bootHeadlessServer({ homeDir, modeFile, harness, headlessHost: false });
    expect(server2.tailscale.enabled).toBe(false);
    expect(server2.tailscale.tsIngressPort).toBeNull();
  });

  it("serializes desired=false with disable() when called while enable() is awaiting preflight/probe", async () => {
    const dir = makeTempDir("afdesk-cd4-race-");
    const homeDir = join(dir, "home");
    const modeFile = writeModeFile(dir, "normal");
    const baseHarness = createFakeTailscaleHarness();
    let releaseProbe!: () => void;
    const probeEntered = new Promise<void>((resolve) => {
      const origProbe = baseHarness.adapter.probeEnvironment;
      baseHarness.adapter.probeEnvironment = async (url, probeOpts) => {
        resolve();
        await new Promise<void>((done) => {
          releaseProbe = done;
        });
        return origProbe(url, probeOpts);
      };
    });

    const server1 = await bootHeadlessServer({ homeDir, modeFile, harness: baseHarness });
    const enablePromise = server1.tailscale.enable();
    await probeEntered;

    const disablePromise = server1.tailscale.disable();
    expect(existsSync(server1.paths.tailscaleServeDesired)).toBe(false);

    releaseProbe();
    await enablePromise;
    await disablePromise;

    expect(JSON.parse(readFileSync(server1.paths.tailscaleServeDesired, "utf8"))).toMatchObject({
      desired: false,
    });
    await server1.close();
    activeServers.pop();

    const server2 = await bootHeadlessServer({
      homeDir,
      modeFile,
      harness: createFakeTailscaleHarness(),
    });
    expect(server2.tailscale.enabled).toBe(false);
    expect(server2.tailscale.tsIngressPort).toBeNull();
  });
});
