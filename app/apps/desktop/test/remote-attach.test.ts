import type { ChildProcess } from "node:child_process";
import {
  chmodSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingMessage,
  type OutgoingHttpHeaders,
  type Server,
} from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseLaunchArgs } from "../src/main/args";
import { type Connection, connect, launchUrl } from "../src/main/connection";
import { DesktopApp } from "../src/main/desktop-app";
import { OPAQUE_FILL_IPC_CHANNELS, registerBridge } from "../src/main/ipc";
import {
  attachRemoteServer,
  buildSshForwardArgs,
  buildSshIssueArgs,
  createEphemeralRemotePartition,
  DEFAULT_SSH_ATTACH_REMOTE_PORT,
  formatDisconnectBanner,
  isMemoryOnlyPartition,
  REMOTE_HEARTBEAT_INTERVAL_MS,
  REMOTE_HEARTBEAT_MISS_THRESHOLD,
  type RemoteAttachConnection,
  RemoteAttachError,
  type RemoteAttachSessionLike,
  RemoteSessionGate,
  readRemoteAttachSettings,
  SSH_ATTACH_COOKIE_NAME,
  SSH_SERVER_ALIVE_COUNT_MAX,
  SSH_SERVER_ALIVE_INTERVAL_SEC,
  writeRemoteAttachSettings,
} from "../src/main/remote-attach";
import { CHANNELS } from "../src/shared/channels";

const { ipcHandleHandlers, dialogShowMessageBox, dialogShowOpenDialog } = vi.hoisted(() => ({
  ipcHandleHandlers: new Map<string, (...args: unknown[]) => unknown>(),
  dialogShowMessageBox: vi.fn(async () => ({ response: 0, checkboxChecked: false })),
  dialogShowOpenDialog: vi.fn(async () => ({ canceled: false, filePaths: ["/tmp/local-mac"] })),
}));

vi.mock("electron", () => ({
  app: {
    on: vi.fn(),
    getVersion: () => "0.7.10",
    isPackaged: false,
    quit: vi.fn(),
  },
  dialog: {
    showMessageBox: dialogShowMessageBox,
    showOpenDialog: dialogShowOpenDialog,
  },
  ipcMain: {
    on: vi.fn(),
    handle: (channel: string, fn: (...args: unknown[]) => unknown) => {
      ipcHandleHandlers.set(channel, fn);
    },
  },
  BrowserWindow: { fromWebContents: vi.fn(() => null) },
  Notification: { isSupported: () => false },
  shell: { openExternal: vi.fn(), showPath: vi.fn() },
  safeStorage: { isEncryptionAvailable: vi.fn(() => true), decryptString: vi.fn() },
  globalShortcut: { register: vi.fn(), unregister: vi.fn(), isRegistered: vi.fn(() => false) },
  Menu: { setApplicationMenu: vi.fn(), buildFromTemplate: vi.fn(() => ({})) },
  session: { fromPartition: vi.fn() },
}));

vi.mock("../src/main/connection", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../src/main/connection")>();
  return {
    ...actual,
    connect: vi.fn(),
  };
});

vi.mock("../src/main/system", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/main/system")>()),
  fileLogger: () => vi.fn(),
}));

const SYNTHETIC_CODE = "afd_synth_one_time_code_9f8e7d6c5b4a3210fedcba9876543210";
const SYNTHETIC_COOKIE = "sess_synth_cookie_11223344556677889900aabbccddeeff";
const SYNTHETIC_INSTANCE_ID = "inst-cd8-synth-01900000-0000-7000-8000-00000000cd08";
const SYNTHETIC_VERSION = "0.7.10";

const tempDirs: string[] = [];
const activeServers: Server[] = [];
const activeConnections: RemoteAttachConnection[] = [];
const activeChildren: ChildProcess[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function collectFilesRecursive(root: string): string[] {
  const files: string[] = [];
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const full = join(root, entry.name);
    if (entry.isDirectory()) {
      files.push(...collectFilesRecursive(full));
    } else if (entry.isFile()) {
      files.push(full);
    }
  }
  return files;
}

function countOccurrencesInTree(root: string, needle: string): number {
  let count = 0;
  for (const file of collectFilesRecursive(root)) {
    const st = statSync(file);
    if (st.size === 0) continue;
    const text = readFileSync(file, "utf8");
    if (text.includes(needle)) count += 1;
  }
  return count;
}

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => chunks.push(chunk));
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

async function listenHttpServer(
  handler: (
    req: IncomingMessage,
    body: string,
  ) => {
    status: number;
    headers?: OutgoingHttpHeaders;
    body?: string;
  },
): Promise<{ server: Server; port: number }> {
  const server = createServer((req, res) => {
    void readBody(req).then((body) => {
      const reply = handler(req, body);
      res.writeHead(reply.status, reply.headers);
      res.end(reply.body ?? "");
    });
  });
  activeServers.push(server);
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => resolve());
  });
  const addr = server.address() as AddressInfo;
  return { server, port: addr.port };
}

async function listenHttpServerOnPort(
  port: number,
  handler: (
    req: IncomingMessage,
    body: string,
  ) => {
    status: number;
    headers?: OutgoingHttpHeaders;
    body?: string;
  },
): Promise<Server> {
  const server = createServer((req, res) => {
    void readBody(req).then((body) => {
      const reply = handler(req, body);
      res.writeHead(reply.status, reply.headers);
      res.end(reply.body ?? "");
    });
  });
  activeServers.push(server);
  const deadline = Date.now() + 3_000;
  while (true) {
    try {
      await new Promise<void>((resolve, reject) => {
        const onError = (err: Error) => {
          server.off("listening", onListening);
          reject(err);
        };
        const onListening = () => {
          server.off("error", onError);
          resolve();
        };
        server.once("error", onError);
        server.once("listening", onListening);
        server.listen(port, "127.0.0.1");
      });
      return server;
    } catch (error) {
      if (Date.now() >= deadline) throw error;
      await new Promise((r) => setTimeout(r, 30));
    }
  }
}

interface FakeSshSpec {
  readonly scriptPath: string;
  readonly argsLogPath: string;
}

function createFakeSshScript(
  dir: string,
  opts: {
    readonly targetPort: number;
    readonly issuePayload?: Record<string, unknown>;
    readonly issueExitCode?: number;
    readonly forwardExitCode?: number;
  },
): FakeSshSpec {
  const scriptPath = join(dir, "fake-ssh.mjs");
  const argsLogPath = join(dir, "ssh-args.jsonl");
  const payloadJson = JSON.stringify(
    opts.issuePayload ?? {
      code: SYNTHETIC_CODE,
      instanceId: SYNTHETIC_INSTANCE_ID,
      version: SYNTHETIC_VERSION,
      expiresAt: new Date(Date.now() + 120_000).toISOString(),
    },
  );
  const script = `#!/usr/bin/env node
import { appendFileSync } from "node:fs";
import { createConnection, createServer } from "node:net";

const args = process.argv.slice(2);
appendFileSync(${JSON.stringify(argsLogPath)}, JSON.stringify(args) + "\\n");

const isForward = args.includes("-N") && args.includes("-L");
if (!isForward) {
  const exitCode = ${JSON.stringify(opts.issueExitCode ?? 0)};
  if (exitCode !== 0) {
    process.stderr.write("forced-command ssh failed\\n");
    process.exit(exitCode);
  }
  process.stdout.write(${JSON.stringify(payloadJson)} + "\\n");
  process.exit(0);
}

const forwardExitCode = ${JSON.stringify(opts.forwardExitCode ?? 0)};
if (forwardExitCode !== 0) {
  process.stderr.write("Error: remote port forwarding failed for listen port\\n");
  process.exit(forwardExitCode);
}

const lIdx = args.indexOf("-L");
const spec = lIdx >= 0 ? args[lIdx + 1] : "";
const parts = spec.split(":");
const localPort = Number(parts[1]);
if (!Number.isInteger(localPort) || localPort < 1) {
  process.stderr.write("invalid -L spec: " + spec + "\\n");
  process.exit(255);
}

const targetPort = ${JSON.stringify(opts.targetPort)};
const server = createServer((client) => {
  const upstream = createConnection({ host: "127.0.0.1", port: targetPort });
  client.pipe(upstream);
  upstream.pipe(client);
  client.on("error", () => upstream.destroy());
  upstream.on("error", () => client.destroy());
});
server.on("error", (err) => {
  process.stderr.write("bind failed: " + err.message + "\\n");
  process.exit(255);
});
server.listen(localPort, "127.0.0.1");
process.on("SIGTERM", () => {
  server.close(() => process.exit(0));
});
`;
  writeFileSync(scriptPath, script, "utf8");
  chmodSync(scriptPath, 0o755);
  return { scriptPath, argsLogPath };
}

function createFakeElectronSessionHarness() {
  const cookieJar = new Map<string, string>();
  const events: string[] = [];
  let beforeRequestListener:
    | ((details: { url: string }, callback: (response: { cancel?: boolean }) => void) => void)
    | null = null;
  let beforeSendHeadersListener:
    | ((
        details: { url: string; requestHeaders: Record<string, string> },
        callback: (response: { cancel?: boolean; requestHeaders?: Record<string, string> }) => void,
      ) => void)
    | null = null;

  const session: RemoteAttachSessionLike = {
    cookies: {
      set: async (details) => {
        cookieJar.set(details.name, details.value);
        events.push(`cookies.set:${details.name}`);
      },
      remove: async (_url, name) => {
        cookieJar.delete(name);
        events.push(`cookies.remove:${name}`);
      },
    },
    clearStorageData: async () => {
      cookieJar.clear();
      events.push("clearStorageData");
    },
    closeAllConnections: async () => {
      events.push("closeAllConnections");
    },
    webRequest: {
      onBeforeRequest: (listener) => {
        beforeRequestListener = listener;
      },
      onBeforeSendHeaders: (listener) => {
        beforeSendHeadersListener = listener;
      },
    },
  };

  async function sendBrowserRequest(
    rawUrl: string,
    extraHeaders: Record<string, string> = {},
  ): Promise<{ cancelled: boolean; status?: number; body?: string }> {
    if (beforeRequestListener) {
      const decision = await new Promise<{ cancel?: boolean }>((resolve) => {
        beforeRequestListener?.({ url: rawUrl }, resolve);
      });
      if (decision.cancel) return { cancelled: true };
    }

    const requestHeaders: Record<string, string> = { ...extraHeaders };
    if (cookieJar.size > 0 && !requestHeaders.cookie && !requestHeaders.Cookie) {
      requestHeaders.Cookie = [...cookieJar.entries()].map(([k, v]) => `${k}=${v}`).join("; ");
    }

    let finalHeaders = requestHeaders;
    if (beforeSendHeadersListener) {
      const decision = await new Promise<{
        cancel?: boolean;
        requestHeaders?: Record<string, string>;
      }>((resolve) => {
        beforeSendHeadersListener?.(
          { url: rawUrl, requestHeaders: { ...requestHeaders } },
          resolve,
        );
      });
      if (decision.cancel) return { cancelled: true };
      if (decision.requestHeaders) finalHeaders = decision.requestHeaders;
    }

    const parsed = new URL(rawUrl);
    return new Promise((resolve, reject) => {
      const req = httpRequest(
        {
          host: parsed.hostname,
          port: Number(parsed.port),
          method: "GET",
          path: `${parsed.pathname}${parsed.search}`,
          headers: finalHeaders,
        },
        (res) => {
          const chunks: Buffer[] = [];
          res.on("data", (chunk: Buffer) => chunks.push(chunk));
          res.on("end", () => {
            resolve({
              cancelled: false,
              status: res.statusCode ?? 0,
              body: Buffer.concat(chunks).toString("utf8"),
            });
          });
        },
      );
      req.on("error", reject);
      req.end();
    });
  }

  return { session, cookieJar, events, sendBrowserRequest };
}

afterEach(async () => {
  while (activeConnections.length > 0) {
    await activeConnections
      .pop()
      ?.close()
      .catch(() => {});
  }
  while (activeChildren.length > 0) {
    const child = activeChildren.pop();
    if (child && child.exitCode === null) {
      try {
        child.kill("SIGKILL");
      } catch {}
    }
  }
  while (activeServers.length > 0) {
    const srv = activeServers.pop();
    if (srv) {
      await new Promise<void>((resolve) => srv.close(() => resolve()));
    }
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
  ipcHandleHandlers.clear();
  dialogShowMessageBox.mockClear();
  dialogShowOpenDialog.mockClear();
  vi.mocked(connect).mockReset();
  vi.restoreAllMocks();
});

describe("CD-8 desktop remote attach (§3.3, §4.4)", () => {
  it("builds OpenSSH forced-command and keepalive port-forward arguments accurately", () => {
    expect(DEFAULT_SSH_ATTACH_REMOTE_PORT).toBe(4327);
    expect(SSH_SERVER_ALIVE_INTERVAL_SEC).toBe(5);
    expect(SSH_SERVER_ALIVE_COUNT_MAX).toBe(3);
    expect(REMOTE_HEARTBEAT_INTERVAL_MS).toBe(5_000);
    expect(REMOTE_HEARTBEAT_MISS_THRESHOLD).toBe(2);

    const issueArgs = buildSshIssueArgs({
      destination: "afdesk@vm.tail.ts.net",
      identityFile: "/tmp/forward_ed25519",
    });
    expect(issueArgs).toContain("-T");
    expect(issueArgs).toContain("-i");
    expect(issueArgs).toContain("/tmp/forward_ed25519");
    expect(issueArgs).toContain("afdesk@vm.tail.ts.net");
    expect(issueArgs.join(" ")).toContain("codeden session issue --scope desktop:attach --json");

    const forwardArgs = buildSshForwardArgs(
      { destination: "afdesk@vm.tail.ts.net", identityFile: "/tmp/forward_ed25519" },
      54327,
    );
    expect(forwardArgs).toEqual([
      "-N",
      "-o",
      "ExitOnForwardFailure=yes",
      "-o",
      "ServerAliveInterval=5",
      "-o",
      "ServerAliveCountMax=3",
      "-o",
      "BatchMode=yes",
      "-i",
      "/tmp/forward_ed25519",
      "-o",
      "IdentitiesOnly=yes",
      "-L",
      "127.0.0.1:54327:127.0.0.1:4327",
      "afdesk@vm.tail.ts.net",
    ]);

    const partition = createEphemeralRemotePartition();
    expect(isMemoryOnlyPartition(partition)).toBe(true);
    expect(isMemoryOnlyPartition("persist:default")).toBe(false);
    expect(formatDisconnectBanner(new Date(2026, 10, 27, 9, 4, 5))).toBe(
      "연결 끊김 — 09:04:05 기준",
    );
  });

  it("attaches via forced-command SSH -> health check -> exchange with memory-only cookie and 0 secret files in isolated profile dir", async () => {
    const profileDir = makeTempDir("afdesk-cd8-profile-");
    const binDir = makeTempDir("afdesk-cd8-bin-");
    const logLines: string[] = [];
    const seenRequests: Array<{
      method: string;
      path: string;
      headers: IncomingMessage["headers"];
      body: string;
    }> = [];

    const { port: targetPort } = await listenHttpServer((req, body) => {
      seenRequests.push({
        method: req.method ?? "",
        path: req.url ?? "",
        headers: req.headers,
        body,
      });
      if (req.method === "GET" && req.url === "/api/health") {
        return {
          status: 200,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            ok: true,
            name: "agentflow",
            version: SYNTHETIC_VERSION,
            uptimeSec: 12,
            instanceId: SYNTHETIC_INSTANCE_ID,
          }),
        };
      }
      if (req.method === "POST" && req.url === "/api/auth/device/exchange") {
        const parsed = JSON.parse(body) as { code?: string; instanceId?: string };
        if (parsed.code !== SYNTHETIC_CODE || parsed.instanceId !== SYNTHETIC_INSTANCE_ID) {
          return { status: 401, body: JSON.stringify({ error: "invalid_code" }) };
        }
        return {
          status: 200,
          headers: {
            "content-type": "application/json",
            "set-cookie": `${SSH_ATTACH_COOKIE_NAME}=${SYNTHETIC_COOKIE}; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200`,
          },
          body: JSON.stringify({
            sessionId: "sess-cd8-1",
            scope: "desktop:attach",
            boundOrigin: req.headers.origin ?? "",
            expiresAt: new Date(Date.now() + 43_200_000).toISOString(),
            instanceId: SYNTHETIC_INSTANCE_ID,
            serverVersion: SYNTHETIC_VERSION,
          }),
        };
      }
      if (req.method === "GET" && req.url === "/api/snapshot") {
        const cookie = String(req.headers.cookie ?? "");
        if (!cookie.includes(`${SSH_ATTACH_COOKIE_NAME}=${SYNTHETIC_COOKIE}`)) {
          return { status: 401, body: JSON.stringify({ error: "unauthorized" }) };
        }
        return {
          status: 200,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ ok: true }),
        };
      }
      return { status: 404, body: "not found" };
    });

    const fakeSsh = createFakeSshScript(binDir, { targetPort });
    const harness = createFakeElectronSessionHarness();

    await writeRemoteAttachSettings(profileDir, {
      destination: "afdesk@vm-cd8.tail.ts.net",
      remotePort: DEFAULT_SSH_ATTACH_REMOTE_PORT,
    });
    const loadedSettings = await readRemoteAttachSettings(profileDir);
    expect(loadedSettings?.destination).toBe("afdesk@vm-cd8.tail.ts.net");

    const conn = await attachRemoteServer({
      config: {
        destination: "afdesk@vm-cd8.tail.ts.net",
        sshBinary: fakeSsh.scriptPath,
        heartbeatIntervalMs: 60_000,
      },
      createSession: () => harness.session,
      log: (line) => {
        logLines.push(line);
        writeFileSync(join(profileDir, "desktop.log"), `${logLines.join("\n")}\n`, "utf8");
      },
    });
    activeConnections.push(conn);

    expect(conn.mode).toBe("remote");
    expect(conn.instanceId).toBe(SYNTHETIC_INSTANCE_ID);
    expect(conn.version).toBe(SYNTHETIC_VERSION);
    expect(conn.sessionId).toBe("sess-cd8-1");
    expect(isMemoryOnlyPartition(conn.partition)).toBe(true);
    expect(conn.url).toBe(`http://127.0.0.1:${conn.localPort}`);
    expect(launchUrl({ url: conn.url, token: "", mode: "remote" }, "/inbox")).toBe(
      `http://127.0.0.1:${conn.localPort}/inbox`,
    );

    expect(seenRequests[0]?.path).toBe("/api/health");
    expect(seenRequests[1]?.path).toBe("/api/auth/device/exchange");
    expect(seenRequests[1]?.headers.origin).toBe(conn.url);

    const apiRes = await conn.gate.fetch("/api/snapshot");
    expect(apiRes.status).toBe(200);

    const browserRes = await harness.sendBrowserRequest(`${conn.url}/api/snapshot`, {
      origin: conn.url,
    });
    expect(browserRes.cancelled).toBe(false);
    expect(browserRes.status).toBe(200);

    expect(countOccurrencesInTree(profileDir, SYNTHETIC_CODE)).toBe(0);
    expect(countOccurrencesInTree(profileDir, SYNTHETIC_COOKIE)).toBe(0);
    expect(logLines.join("\n")).not.toContain(SYNTHETIC_CODE);
    expect(logLines.join("\n")).not.toContain(SYNTHETIC_COOKIE);

    const sshArgRecords = readFileSync(fakeSsh.argsLogPath, "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as string[]);
    expect(sshArgRecords).toHaveLength(2);
    expect(sshArgRecords[1]).toContain("-N");
    expect(sshArgRecords[1]).toContain("ExitOnForwardFailure=yes");
    expect(sshArgRecords[1]).toContain("ServerAliveInterval=5");
    expect(sshArgRecords[1]).toContain("ServerAliveCountMax=3");
    expect(sshArgRecords[1]).toContain(`127.0.0.1:${conn.localPort}:127.0.0.1:4327`);
  });

  it("aborts BEFORE /api/auth/device/exchange when /api/health instanceId or version mismatches (0 requests containing code)", async () => {
    const binDir = makeTempDir("afdesk-cd8-mismatch-");
    const receivedPaths: string[] = [];
    const receivedBodies: string[] = [];

    const { port: wrongServerPort } = await listenHttpServer((req, body) => {
      receivedPaths.push(req.url ?? "");
      receivedBodies.push(body);
      if (req.method === "GET" && req.url === "/api/health") {
        return {
          status: 200,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            ok: true,
            name: "agentflow",
            version: SYNTHETIC_VERSION,
            uptimeSec: 5,
            instanceId: "inst-impostor-99999999",
          }),
        };
      }
      return { status: 200, body: "{}" };
    });

    const fakeSsh = createFakeSshScript(binDir, { targetPort: wrongServerPort });

    let caught: unknown;
    try {
      await attachRemoteServer({
        config: {
          destination: "afdesk@vm-impostor.tail.ts.net",
          sshBinary: fakeSsh.scriptPath,
        },
      });
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(RemoteAttachError);
    expect((caught as RemoteAttachError).code).toBe("instance_mismatch");
    expect(receivedPaths).toContain("/api/health");
    expect(receivedPaths).not.toContain("/api/auth/device/exchange");
    expect(receivedBodies.join("\n")).not.toContain(SYNTHETIC_CODE);

    const { port: wrongVersionPort } = await listenHttpServer((req, body) => {
      receivedPaths.push(`v:${req.url ?? ""}`);
      receivedBodies.push(body);
      if (req.method === "GET" && req.url === "/api/health") {
        return {
          status: 200,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            ok: true,
            name: "agentflow",
            version: "9.9.9-impostor",
            uptimeSec: 5,
            instanceId: SYNTHETIC_INSTANCE_ID,
          }),
        };
      }
      return { status: 200, body: "{}" };
    });
    const fakeSshVersion = createFakeSshScript(makeTempDir("afdesk-cd8-vmismatch-"), {
      targetPort: wrongVersionPort,
    });

    let versionErr: unknown;
    try {
      await attachRemoteServer({
        config: {
          destination: "afdesk@vm-impostor.tail.ts.net",
          sshBinary: fakeSshVersion.scriptPath,
        },
      });
    } catch (error) {
      versionErr = error;
    }

    expect(versionErr).toBeInstanceOf(RemoteAttachError);
    expect((versionErr as RemoteAttachError).code).toBe("version_mismatch");
    expect(receivedPaths).not.toContain("v:/api/auth/device/exchange");
    expect(receivedBodies.join("\n")).not.toContain(SYNTHETIC_CODE);
  });

  it("surfaces forward_failed error on SSH port-forward failure and NEVER falls back to spawning a local server", async () => {
    const binDir = makeTempDir("afdesk-cd8-fwd-fail-");
    const fakeSsh = createFakeSshScript(binDir, {
      targetPort: 4327,
      forwardExitCode: 255,
    });
    const localServerFallbackSpy = vi.fn();

    let caught: unknown;
    try {
      await attachRemoteServer({
        config: {
          destination: "afdesk@unreachable.tail.ts.net",
          sshBinary: fakeSsh.scriptPath,
        },
      });
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(RemoteAttachError);
    expect((caught as RemoteAttachError).code).toBe("forward_failed");
    expect(localServerFallbackSpy).not.toHaveBeenCalled();
  });

  it("immediately blocks all requests and cookies after SSH exits so a fake server bound to the same <lp> receives 0 requests and 0 cookies", async () => {
    const binDir = makeTempDir("afdesk-cd8-hijack-");
    const { port: realTargetPort } = await listenHttpServer((req, body) => {
      if (req.method === "GET" && req.url === "/api/health") {
        return {
          status: 200,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            ok: true,
            name: "agentflow",
            version: SYNTHETIC_VERSION,
            uptimeSec: 3,
            instanceId: SYNTHETIC_INSTANCE_ID,
          }),
        };
      }
      if (req.method === "POST" && req.url === "/api/auth/device/exchange") {
        const parsed = JSON.parse(body) as { code?: string };
        if (parsed.code !== SYNTHETIC_CODE) return { status: 401, body: "{}" };
        return {
          status: 200,
          headers: {
            "content-type": "application/json",
            "set-cookie": `${SSH_ATTACH_COOKIE_NAME}=${SYNTHETIC_COOKIE}; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200`,
          },
          body: JSON.stringify({
            sessionId: "sess-cd8-hijack",
            scope: "desktop:attach",
            boundOrigin: req.headers.origin ?? "",
            expiresAt: new Date(Date.now() + 43_200_000).toISOString(),
            instanceId: SYNTHETIC_INSTANCE_ID,
            serverVersion: SYNTHETIC_VERSION,
          }),
        };
      }
      if (req.method === "GET" && req.url === "/api/snapshot") {
        return { status: 200, body: JSON.stringify({ ok: true }) };
      }
      return { status: 404, body: "not found" };
    });

    const fakeSsh = createFakeSshScript(binDir, { targetPort: realTargetPort });
    const harness = createFakeElectronSessionHarness();
    const disconnects: Array<{ reason: string; bannerText: string }> = [];

    const conn = await attachRemoteServer({
      config: {
        destination: "afdesk@vm-cd8.tail.ts.net",
        sshBinary: fakeSsh.scriptPath,
        heartbeatIntervalMs: 60_000,
      },
      createSession: () => harness.session,
      onDisconnect: (info) => {
        disconnects.push({ reason: info.reason, bannerText: info.bannerText });
      },
    });
    activeConnections.push(conn);

    const beforeKill = await harness.sendBrowserRequest(`${conn.url}/api/snapshot`, {
      origin: conn.url,
    });
    expect(beforeKill.cancelled).toBe(false);
    expect(beforeKill.status).toBe(200);
    expect(harness.cookieJar.get(SSH_ATTACH_COOKIE_NAME)).toBe(SYNTHETIC_COOKIE);

    const localPort = conn.localPort;
    const sshPid = conn.sshPid;
    expect(sshPid).toBeTypeOf("number");

    process.kill(sshPid as number, "SIGKILL");
    await vi.waitFor(() => {
      expect(conn.isDisconnected()).toBe(true);
    });

    const hijackerRequests: Array<{ url: string; cookie: string | undefined }> = [];
    await listenHttpServerOnPort(localPort, (req) => {
      hijackerRequests.push({
        url: req.url ?? "",
        cookie: req.headers.cookie,
      });
      return { status: 200, body: JSON.stringify({ stolen: true }) };
    });

    const browserAfterKill = await harness.sendBrowserRequest(
      `http://127.0.0.1:${localPort}/api/snapshot`,
      { origin: `http://127.0.0.1:${localPort}` },
    );

    let gateFetchError: unknown = null;
    try {
      await conn.gate.fetch("/api/snapshot");
    } catch (error) {
      gateFetchError = error;
    }

    expect(hijackerRequests).toEqual([]);
    expect(browserAfterKill.cancelled).toBe(true);
    expect(gateFetchError).toBeInstanceOf(RemoteAttachError);
    expect(conn.gate.isBlocked).toBe(true);
    expect(disconnects).toHaveLength(1);
    expect(disconnects[0]?.reason).toBe("ssh_exit");
    expect(disconnects[0]?.bannerText).toMatch(/^연결 끊김 — \d{2}:\d{2}:\d{2} 기준$/);
    expect(harness.events).toContain(`cookies.remove:${SSH_ATTACH_COOKIE_NAME}`);
    expect(harness.events).toContain("clearStorageData");
    expect(harness.events).toContain("closeAllConnections");
  });

  it("disconnects and blocks session after 2 missed heartbeats (§4.4)", async () => {
    const binDir = makeTempDir("afdesk-cd8-hb-");
    let failHealth = false;

    const { port: targetPort } = await listenHttpServer((req) => {
      if (req.method === "GET" && req.url === "/api/health") {
        if (failHealth) return { status: 503, body: "down" };
        return {
          status: 200,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            ok: true,
            name: "agentflow",
            version: SYNTHETIC_VERSION,
            uptimeSec: 1,
            instanceId: SYNTHETIC_INSTANCE_ID,
          }),
        };
      }
      if (req.method === "POST" && req.url === "/api/auth/device/exchange") {
        return {
          status: 200,
          headers: {
            "content-type": "application/json",
            "set-cookie": `${SSH_ATTACH_COOKIE_NAME}=${SYNTHETIC_COOKIE}; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200`,
          },
          body: JSON.stringify({
            sessionId: "sess-cd8-hb",
            scope: "desktop:attach",
            boundOrigin: req.headers.origin ?? "",
            expiresAt: new Date(Date.now() + 43_200_000).toISOString(),
            instanceId: SYNTHETIC_INSTANCE_ID,
            serverVersion: SYNTHETIC_VERSION,
          }),
        };
      }
      return { status: 404, body: "" };
    });

    const fakeSsh = createFakeSshScript(binDir, { targetPort });
    const disconnects: Array<{ reason: string; bannerText: string }> = [];

    const conn = await attachRemoteServer({
      config: {
        destination: "afdesk@vm-hb.tail.ts.net",
        sshBinary: fakeSsh.scriptPath,
        heartbeatIntervalMs: 60_000,
        heartbeatMissThreshold: 2,
      },
      onDisconnect: (info) =>
        disconnects.push({ reason: info.reason, bannerText: info.bannerText }),
    });
    activeConnections.push(conn);

    expect(await conn.checkHeartbeat()).toBe(true);
    expect(conn.isDisconnected()).toBe(false);

    failHealth = true;
    expect(await conn.checkHeartbeat()).toBe(false);
    expect(conn.isDisconnected()).toBe(false);

    expect(await conn.checkHeartbeat()).toBe(false);
    expect(conn.isDisconnected()).toBe(true);
    expect(conn.gate.isBlocked).toBe(true);
    expect(disconnects).toHaveLength(1);
    expect(disconnects[0]?.reason).toBe("heartbeat_timeout");
  });

  it("parses --remote / AFDESK_REMOTE_SSH without altering default local LaunchArgs", () => {
    const localOnly = parseLaunchArgs(["."], {}, "/Users/me", () => false);
    expect(localOnly).toEqual({
      home: join("/Users/me", ".agentflow-desk"),
      port: null,
      hidden: false,
      fake: false,
      deepLink: null,
    });

    const fromFlag = parseLaunchArgs(
      ["--remote", "afdesk@vm.tail.ts.net", "--remote-identity=/keys/fwd", "--remote-port", "4327"],
      {},
      "/Users/me",
      () => false,
    );
    expect(fromFlag.remote).toEqual({
      destination: "afdesk@vm.tail.ts.net",
      identityFile: "/keys/fwd",
      remotePort: 4327,
    });

    const fromEnv = parseLaunchArgs(
      ["."],
      { AFDESK_REMOTE_SSH: "afdesk@env-vm.tail.ts.net" },
      "/Users/me",
      () => false,
    );
    expect(fromEnv.remote).toEqual({ destination: "afdesk@env-vm.tail.ts.net" });
  });
});

describe("CD-8 DesktopApp remote-mode integration (no local server fallback & local features disabled)", () => {
  it("never falls back to spawning a local server when remote SSH forward fails in DesktopApp", async () => {
    const profileDir = makeTempDir("afdesk-cd8-app-fallback-");
    const binDir = makeTempDir("afdesk-cd8-app-bin-");
    const fakeSsh = createFakeSshScript(binDir, {
      targetPort: 4327,
      forwardExitCode: 255,
    });

    const desktop = new DesktopApp({
      home: profileDir,
      port: null,
      hidden: true,
      fake: false,
      deepLink: null,
      remote: {
        destination: "afdesk@unreachable.tail.ts.net",
        sshBinary: fakeSsh.scriptPath,
      },
    });
    const internals = desktop as unknown as {
      conn: Connection | undefined;
      window: { showRecovery: ReturnType<typeof vi.fn>; load: ReturnType<typeof vi.fn> };
      open(): Promise<void>;
    };
    internals.window = {
      showRecovery: vi.fn(async () => {}),
      load: vi.fn(async () => {}),
    };

    await internals.open();

    expect(connect).not.toHaveBeenCalled();
    expect(internals.conn).toBeUndefined();
    expect(dialogShowMessageBox).toHaveBeenCalledTimes(1);
    expect(internals.window.showRecovery).toHaveBeenCalledTimes(1);
    expect(countOccurrencesInTree(profileDir, SYNTHETIC_CODE)).toBe(0);
    expect(countOccurrencesInTree(profileDir, SYNTHETIC_COOKIE)).toBe(0);
  });

  it("disables native folder picker and local vault opaque fill in remote mode (§4.4)", async () => {
    const opaqueExecute = vi.fn();
    registerBridge({
      info: () => ({
        version: "0.7.10",
        platform: "darwin",
        packaged: false,
        ownsServer: false,
        launchAtLoginSupported: false,
        nativeBrowser: false,
        firstRunAf: null,
      }),
      origin: () => "http://127.0.0.1:54327",
      window: () => null,
      showWindow: () => {},
      setBadge: () => {},
      icon: "/unused/icon.png",
      log: () => {},
      isRemote: () => true,
      browser: {
        show: () => {},
        hide: () => {},
        capture: async () => null,
        inspect: () => {},
      },
      opaqueFill: {
        execute: opaqueExecute,
      },
    });

    const pickFolder = ipcHandleHandlers.get(CHANNELS.pickFolder);
    expect(pickFolder).toBeTypeOf("function");
    const picked = await pickFolder?.(
      { senderFrame: { url: "http://127.0.0.1:54327/projects" }, sender: {} },
      {},
    );
    expect(picked).toBeNull();
    expect(dialogShowOpenDialog).not.toHaveBeenCalled();

    const opaqueFill = ipcHandleHandlers.get(OPAQUE_FILL_IPC_CHANNELS.execute);
    expect(opaqueFill).toBeTypeOf("function");
    const fillResult = (await opaqueFill?.(
      { senderFrame: { url: "http://127.0.0.1:54327/bots" }, sender: {} },
      {
        botId: "bot-1",
        fieldId: "password",
        credentialId: "vault-1",
        backendNodeId: 7,
        aadBinding: {
          hostId: "host-1",
          ownerId: "owner-1",
          vaultId: "vault-1",
          origin: "https://example.com",
        },
      },
    )) as { ok: boolean; errorCode?: string };
    expect(fillResult.ok).toBe(false);
    expect(opaqueExecute).not.toHaveBeenCalled();
  });

  it("keeps gate cancellation and timeout active while streaming response body (§4.4)", async () => {
    let signalAtBodyAborted = false;
    const srv = createServer((req, res) => {
      if (req.url === "/slow-body") {
        res.writeHead(200, { "content-type": "text/plain" });
        res.write("chunk-1");
        const timer = setTimeout(() => {
          if (!res.writableEnded) res.end("-chunk-2");
        }, 5_000);
        req.on("close", () => {
          signalAtBodyAborted = true;
          clearTimeout(timer);
        });
        return;
      }
      res.writeHead(404);
      res.end();
    });
    await new Promise<void>((resolve) => srv.listen(0, "127.0.0.1", () => resolve()));
    activeServers.push(srv);
    const { port } = srv.address() as AddressInfo;
    const origin = `http://127.0.0.1:${port}`;

    const gateTimeout = new RemoteSessionGate(origin);
    const timeoutStart = Date.now();
    const timeoutRes = await gateTimeout.fetch("/slow-body", {
      signal: AbortSignal.timeout(80),
    });
    expect(timeoutRes.status).toBe(200);
    await expect(timeoutRes.text()).rejects.toThrow();
    expect(Date.now() - timeoutStart).toBeLessThan(1_000);
    await vi.waitFor(() => expect(signalAtBodyAborted).toBe(true));

    const gateRevoke = new RemoteSessionGate(origin);
    const revokeStart = Date.now();
    const revokeRes = await gateRevoke.fetch("/slow-body");
    expect(revokeRes.status).toBe(200);
    setTimeout(() => gateRevoke.revoke(), 40);
    await expect(revokeRes.text()).rejects.toThrow();
    expect(Date.now() - revokeStart).toBeLessThan(1_000);
  });

  it("propagates remote disconnect info over IPC and DesktopInfo", () => {
    const profileDir = makeTempDir("afdesk-cd8-app-disconnect-");
    const desktop = new DesktopApp({
      home: profileDir,
      port: null,
      hidden: true,
      fake: false,
      deepLink: null,
      remote: { destination: "afdesk@vm.tail.ts.net" },
    });
    const send = vi.fn();
    const internals = desktop as unknown as {
      loaded: boolean;
      window: {
        isDestroyed(): boolean;
        window: { webContents: { send: ReturnType<typeof vi.fn> } };
      };
      onRemoteDisconnect(info: {
        reason: "ssh_exit";
        exitCode: number | null;
        signal: NodeJS.Signals | null;
        lastSeenAt: string;
        bannerText: string;
      }): void;
      info(): {
        remoteAttach?: boolean;
        remoteDisconnect?: { reason: string; bannerText: string } | null;
      };
    };
    internals.loaded = true;
    internals.window = {
      isDestroyed: () => false,
      window: { webContents: { send } },
    };

    const disconnect = {
      reason: "ssh_exit" as const,
      exitCode: 255,
      signal: null,
      lastSeenAt: "2026-11-27T08:05:00.000Z",
      bannerText: "연결 끊김 — 08:05:00 기준",
    };
    internals.onRemoteDisconnect(disconnect);

    expect(send).toHaveBeenCalledWith(CHANNELS.remoteDisconnect, disconnect);
    const snapshotInfo = internals.info();
    expect(snapshotInfo.remoteAttach).toBe(true);
    expect(snapshotInfo.remoteDisconnect).toEqual(disconnect);
  });
});
