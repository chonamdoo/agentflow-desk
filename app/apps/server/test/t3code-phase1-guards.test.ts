import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CODEDEN_VERSION,
  RUNNER_PROTOCOL_VERSION,
  type RunnerCommandName,
  type RunnerCommandOf,
  type RunnerLock,
  type RunnerToServerMessage,
  type RunnerWelcome,
  type ServerToRunnerMessage,
  type UserInput,
} from "@codeden/contracts";
import { omittedNonUtf8Placeholder } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type WebSocket, WebSocketServer } from "ws";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { McpTokenStore } from "../src/mcp/tokens";
import { RunnerClient } from "../src/runner/client";
import type { ArtifactService } from "../src/services/artifacts";
import { ServiceError } from "../src/services/errors";
import type { ProjectService } from "../src/services/projects/project-service";
import type { RunnerPort } from "../src/services/runner-port";
import { SessionLauncher } from "../src/services/sessions/launcher";
import { sampleSession } from "./helpers";
import { createAttachmentFixture, owner } from "./support/attachments";
import { createGithubEnv, type GithubEnv } from "./support/github-env";
import { removeTree } from "./support/remove-tree";

describe("t3code Phase-1 server guards (#40310 non-UTF-8 attachment isolation, #40284/#40300 role MCP readiness gate)", () => {
  let attachFixture: ReturnType<typeof createAttachmentFixture>;
  let artifacts: ArtifactService;
  let env: GithubEnv;

  beforeEach(() => {
    attachFixture = createAttachmentFixture();
    ({ artifacts } = attachFixture);
    env = createGithubEnv();
  });

  afterEach(async () => {
    await attachFixture.close();
    await env.close();
  });

  it("#40310: normalizes UTF-16 BOM uploads to UTF-8 and isolates GBK/EUC-KR non-UTF-8 uploads without poisoning subsequent turns", () => {
    const utf16Bytes = Buffer.concat([
      Buffer.from([0xff, 0xfe]),
      Buffer.from("name,value\nalpha,1\n", "utf16le"),
    ]);
    const utf16Input: UserInput = {
      text: "Check utf16 csv",
      attachments: [
        {
          type: "file",
          path: "utf16.csv",
          name: "utf16.csv",
          mediaType: "text/csv",
          source: { type: "base64", data: utf16Bytes.toString("base64") },
        },
      ],
    };
    const storedUtf16 = artifacts.externalizeAttachments(utf16Input, owner);
    const resolvedUtf16 = artifacts.resolveAttachments(storedUtf16, owner);
    expect(resolvedUtf16.attachments).toHaveLength(1);
    const utf16Attachment = resolvedUtf16.attachments[0];
    if (utf16Attachment?.type !== "file") throw new Error("expected file attachment");
    expect(readFileSync(utf16Attachment.path, "utf8")).toBe("name,value\nalpha,1\n");

    const gbkBytes = Buffer.from([0xb0, 0xa1, 0x2c, 0xc4, 0xe3, 0xba, 0xc3, 0x0a]);
    const gbkInput: UserInput = {
      text: "Inspect export",
      attachments: [
        {
          type: "file",
          path: "export.csv",
          name: "export.csv",
          mediaType: "text/csv",
          source: { type: "base64", data: gbkBytes.toString("base64") },
        },
      ],
    };
    const storedGbk = artifacts.externalizeAttachments(gbkInput, owner);
    expect(storedGbk.attachments).toHaveLength(1);

    const resolvedGbk = artifacts.resolveAttachments(storedGbk, owner);
    expect(resolvedGbk.attachments).toEqual([]);
    expect(resolvedGbk.text).toContain("Inspect export");
    expect(resolvedGbk.text).toContain(omittedNonUtf8Placeholder("export.csv"));

    const plainFollowUp: UserInput = { text: "Next plain turn", attachments: [] };
    expect(artifacts.resolveAttachments(plainFollowUp, owner)).toEqual(plainFollowUp);

    const localBadPath = join(attachFixture.dir, "local-gbk.csv");
    writeFileSync(localBadPath, gbkBytes);
    const resolvedLocal = artifacts.resolveAttachments(
      {
        text: "Local bad file",
        attachments: [
          { type: "file", path: localBadPath, name: "local-gbk.csv", mediaType: "text/csv" },
        ],
      },
      owner,
    );
    expect(resolvedLocal.attachments).toEqual([]);
    expect(resolvedLocal.text).toContain(omittedNonUtf8Placeholder("local-gbk.csv"));
  });

  it("#40284/#40300: PM and Orchestrator role sessions wait for MCP proxy readiness before session.start and fail closed when MCP stays unavailable", async () => {
    const startedCommands: Array<RunnerCommandOf<"session.start">> = [];
    let currentProxyUrl: string | null = null;
    let resolveProxy: ((url: string | null) => void) | undefined;

    const delayedRunner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "r-mcp-gate",
      providers: () =>
        [
          {
            id: "claude",
            displayName: "Claude",
            capabilities: { resume: true, vendorHistory: false },
          },
        ] as unknown as ReturnType<RunnerPort["providers"]>,
      mcpProxyUrl: () => currentProxyUrl,
      waitForConnection: async () => true,
      waitForMcpProxy: async () =>
        new Promise<string | null>((resolve) => {
          resolveProxy = (url) => {
            currentProxyUrl = url;
            resolve(url);
          };
        }),
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "workspace.prepare") {
          return {
            cwd: env.dir,
            worktreePath: null,
            branch: null,
            baseBranch: null,
            setupNote: null,
          };
        }
        if (command.name === "session.start") {
          startedCommands.push(command);
          return { resumeToken: "res-pm-1" };
        }
        return {};
      }) as RunnerPort["request"],
    };

    const tokens = new McpTokenStore(env.db.db);
    const launcher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: () => env.localProject,
      } as unknown as ProjectService,
      runner: delayedRunner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
      mcpReadyTimeoutMs: 500,
    });

    const pmSession = {
      ...sampleSession,
      id: "sess-pm-gate",
      role: "pm" as const,
      projectId: env.localProject.id,
      status: "starting" as const,
      cwd: env.dir,
    };
    env.repo.create(pmSession, {
      workspaceMode: "repo_root",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    const launchPromise = launcher.launch(pmSession.id, {
      workspace: { mode: "repo_root" },
      input: { text: "Check project status", attachments: [] },
    });

    await new Promise((r) => setTimeout(r, 40));
    expect(startedCommands).toHaveLength(0);

    resolveProxy?.("http://127.0.0.1:41234/mcp");
    await launchPromise;

    expect(startedCommands).toHaveLength(1);
    expect(startedCommands[0]?.options.mcpServers).toHaveLength(1);
    expect(startedCommands[0]?.options.mcpServers[0]).toMatchObject({
      transport: "http",
      url: "http://127.0.0.1:41234/mcp",
      trusted: true,
    });

    const deadMcpRunner: RunnerPort = {
      ...delayedRunner,
      mcpProxyUrl: () => null,
      waitForMcpProxy: async () => null,
    };
    const deadLauncher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: () => env.localProject,
      } as unknown as ProjectService,
      runner: deadMcpRunner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
      mcpReadyTimeoutMs: 50,
    });

    const orchSession = {
      ...sampleSession,
      id: "sess-orch-gate-fail",
      role: "orchestrator" as const,
      projectId: null,
      status: "starting" as const,
      cwd: env.dir,
    };
    env.repo.create(orchSession, {
      workspaceMode: "repo_root",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    await expect(
      deadLauncher.resume(orchSession, { text: "List projects", attachments: [] }),
    ).rejects.toSatisfy(
      (err: unknown) => err instanceof ServiceError && err.code === "mcp_not_ready",
    );
    expect(startedCommands).toHaveLength(1);
  });
});

describe("RunnerClient.waitForMcpProxy direct protocol guards", () => {
  let dir: string;
  let server: ReturnType<typeof createServer>;
  let wss: WebSocketServer;
  let port: number;
  let sockets: WebSocket[];
  let configureHandler: (ws: WebSocket, id: string, connectionIndex: number) => void;
  let connectionCount: number;

  beforeEach(async () => {
    dir = mkdtempSync(join(tmpdir(), "codeden-mcp-wait-"));
    sockets = [];
    connectionCount = 0;
    configureHandler = () => undefined;
    server = createServer((_req, res) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: true }));
    });
    wss = new WebSocketServer({ server });
    wss.on("connection", (ws) => {
      const connIndex = ++connectionCount;
      sockets.push(ws);
      ws.on("message", (raw) => {
        const msg = JSON.parse(raw.toString()) as ServerToRunnerMessage;
        if (msg.type === "hello") {
          const welcome: RunnerWelcome = {
            type: "welcome",
            protocolVersion: RUNNER_PROTOCOL_VERSION,
            runnerId: "r-mcp-same",
            runnerVersion: CODEDEN_VERSION,
            pid: process.pid,
            startedAt: new Date().toISOString(),
            capabilities: { pty: true, browser: false, git: true, mcpProxy: true },
            providers: [],
            sessions: [],
            journal: { lastSeq: 0, unacked: 0 },
            draining: false,
          };
          ws.send(JSON.stringify(welcome));
        } else if (msg.type === "command" && msg.command.name === "runner.configure") {
          configureHandler(ws, msg.id, connIndex);
        }
      });
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    port = (server.address() as AddressInfo).port;
  });

  afterEach(async () => {
    for (const ws of sockets) ws.terminate();
    await new Promise<void>((resolve) => wss.close(() => resolve()));
    await new Promise<void>((resolve) => server.close(() => resolve()));
    await removeTree(dir);
  });

  function createClient(mcpUpstreamUrl?: string) {
    const lock: RunnerLock = {
      pid: process.pid,
      port,
      token: "test-token-mcp-wait",
      version: CODEDEN_VERSION,
      protocolVersion: RUNNER_PROTOCOL_VERSION,
      runnerId: "r-mcp-same",
      startedAt: new Date().toISOString(),
      providers: [],
    };
    const lockDir = join(dir, "runner");
    mkdirSync(lockDir, { recursive: true });
    const lockFile = join(lockDir, "runner.json");
    writeFileSync(lockFile, JSON.stringify(lock));
    const database = openDatabase(join(dir, `codeden-${Math.random().toString(36).slice(2)}.db`));
    const store = new EventStore(database.db);
    const client = new RunnerClient({
      db: database.db,
      store,
      home: dir,
      lockFile,
      launch: null,
      pingIntervalMs: 0,
      ...(mcpUpstreamUrl !== undefined ? { mcpUpstreamUrl } : {}),
    });
    return { client, database };
  }

  it("resolves waitForMcpProxy when delayed runner.configure completes", async () => {
    let pendingReply: (() => void) | undefined;
    configureHandler = (ws, id) => {
      pendingReply = () => {
        const reply: RunnerToServerMessage = {
          type: "result",
          id,
          ok: true,
          result: { mcpProxyUrl: "http://127.0.0.1:45555/mcp" },
        };
        ws.send(JSON.stringify(reply));
      };
    };
    const { client, database } = createClient("http://127.0.0.1:40000/mcp");
    try {
      await client.start();
      await vi.waitUntil(() => pendingReply !== undefined, { timeout: 3_000, interval: 10 });
      expect(client.mcpProxyUrl).toBeNull();
      const waiting = client.waitForMcpProxy(3_000);
      pendingReply?.();
      await expect(waiting).resolves.toBe("http://127.0.0.1:45555/mcp");
      expect(client.mcpProxyUrl).toBe("http://127.0.0.1:45555/mcp");
    } finally {
      await client.stop();
      database.close();
    }
  });

  it("fails fast after settled null when mcpUpstreamUrl is omitted or runner.configure fails", async () => {
    const { client: unconfiguredClient, database: db1 } = createClient(undefined);
    try {
      await unconfiguredClient.start();
      const t0 = Date.now();
      await expect(unconfiguredClient.waitForMcpProxy(5_000)).resolves.toBeNull();
      expect(Date.now() - t0).toBeLessThan(500);
    } finally {
      await unconfiguredClient.stop();
      db1.close();
    }

    configureHandler = (ws, id) => {
      const reply: RunnerToServerMessage = {
        type: "result",
        id,
        ok: false,
        error: { code: "configure_failed", message: "proxy disabled" },
      };
      ws.send(JSON.stringify(reply));
    };
    const { client: failedClient, database: db2 } = createClient("http://127.0.0.1:40000/mcp");
    try {
      await failedClient.start();
      const t1 = Date.now();
      await expect(failedClient.waitForMcpProxy(5_000)).resolves.toBeNull();
      expect(Date.now() - t1).toBeLessThan(500);
      const t2 = Date.now();
      await expect(failedClient.waitForMcpProxy(5_000)).resolves.toBeNull();
      expect(Date.now() - t2).toBeLessThan(500);
    } finally {
      await failedClient.stop();
      db2.close();
    }
  });

  it("ignores stale runner.configure settlement after disconnect and reconnect with the same runnerId", async () => {
    let firstSocket: WebSocket | undefined;
    let secondReply: (() => void) | undefined;
    let secondConfigureSeen = false;
    let resolveStaleConfigure: ((value: { mcpProxyUrl: string | null }) => void) | undefined;
    configureHandler = (ws, id, connIndex) => {
      if (connIndex === 1) {
        firstSocket = ws;
        return;
      }
      secondConfigureSeen = true;
      secondReply = () => {
        const reply: RunnerToServerMessage = {
          type: "result",
          id,
          ok: true,
          result: { mcpProxyUrl: "http://127.0.0.1:46666/mcp" },
        };
        ws.send(JSON.stringify(reply));
      };
    };

    const { client, database } = createClient("http://127.0.0.1:40000/mcp");
    const realRequest = client.request.bind(client);
    let configureCalls = 0;
    vi.spyOn(client, "request").mockImplementation(((command, timeoutMs) => {
      if (command.name === "runner.configure" && ++configureCalls === 1) {
        return new Promise<{ mcpProxyUrl: string | null }>((resolve) => {
          resolveStaleConfigure = resolve;
        });
      }
      return realRequest(command, timeoutMs);
    }) as typeof client.request);
    try {
      await client.start();
      await vi.waitUntil(() => resolveStaleConfigure !== undefined && sockets.length >= 1, {
        timeout: 3_000,
        interval: 10,
      });
      firstSocket = sockets[0];
      const firstWaiter = client.waitForMcpProxy(3_000);
      firstSocket?.terminate();
      await expect(firstWaiter).resolves.toBeNull();

      await vi.waitUntil(() => secondConfigureSeen, { timeout: 5_000, interval: 10 });
      let secondResolved = false;
      const secondWaiter = client.waitForMcpProxy(3_000).then((url) => {
        secondResolved = true;
        return url;
      });
      resolveStaleConfigure?.({ mcpProxyUrl: "http://127.0.0.1:11111/stale" });
      await new Promise((r) => setTimeout(r, 40));
      expect(secondResolved).toBe(false);
      expect(client.mcpProxyUrl).toBeNull();

      secondReply?.();
      await expect(secondWaiter).resolves.toBe("http://127.0.0.1:46666/mcp");
      expect(client.mcpProxyUrl).toBe("http://127.0.0.1:46666/mcp");
    } finally {
      await client.stop();
      database.close();
    }
  });

  it("ignores stale runner.configure rejection after disconnect and reconnect with the same runnerId", async () => {
    let secondReply: (() => void) | undefined;
    let secondConfigureSeen = false;
    let rejectStaleConfigure: ((err: Error) => void) | undefined;
    configureHandler = (ws, id, connIndex) => {
      if (connIndex === 1) return;
      secondConfigureSeen = true;
      secondReply = () => {
        const reply: RunnerToServerMessage = {
          type: "result",
          id,
          ok: true,
          result: { mcpProxyUrl: "http://127.0.0.1:47777/mcp" },
        };
        ws.send(JSON.stringify(reply));
      };
    };

    const { client, database } = createClient("http://127.0.0.1:40000/mcp");
    const realRequest = client.request.bind(client);
    let configureCalls = 0;
    vi.spyOn(client, "request").mockImplementation(((command, timeoutMs) => {
      if (command.name === "runner.configure" && ++configureCalls === 1) {
        return new Promise((_resolve, reject) => {
          rejectStaleConfigure = reject;
        });
      }
      return realRequest(command, timeoutMs);
    }) as typeof client.request);
    try {
      await client.start();
      await vi.waitUntil(() => rejectStaleConfigure !== undefined && sockets.length >= 1, {
        timeout: 3_000,
        interval: 10,
      });
      const firstWaiter = client.waitForMcpProxy(3_000);
      sockets[0]?.terminate();
      await expect(firstWaiter).resolves.toBeNull();

      await vi.waitUntil(() => secondConfigureSeen, { timeout: 5_000, interval: 10 });
      let secondResolved = false;
      const secondWaiter = client.waitForMcpProxy(3_000).then((url) => {
        secondResolved = true;
        return url;
      });
      rejectStaleConfigure?.(new Error("stale configure failed"));
      await new Promise((r) => setTimeout(r, 40));
      expect(secondResolved).toBe(false);
      expect(client.mcpProxyUrl).toBeNull();

      secondReply?.();
      await expect(secondWaiter).resolves.toBe("http://127.0.0.1:47777/mcp");
      expect(client.mcpProxyUrl).toBe("http://127.0.0.1:47777/mcp");
    } finally {
      await client.stop();
      database.close();
    }
  });
});
