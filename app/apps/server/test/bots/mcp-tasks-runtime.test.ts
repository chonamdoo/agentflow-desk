import { createHash } from "node:crypto";
import {
  appendFileSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { McpFileUploadRequiredWire, McpSkillManifestWire } from "@codeden/contracts";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { CreateTaskResultSchema } from "@modelcontextprotocol/sdk/types.js";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { AfDelegationManager } from "../../src/bots/af-delegation/af-delegation";
import {
  approveRequestRecord,
  createApprovalRequestRecord,
} from "../../src/bots/core/bot-approvals-store";
import { BotStore } from "../../src/bots/core/bot-store";
import {
  evaluateCapabilityGate,
  HttpMcpTransport,
  McpClientError,
  type McpTransport,
  type McpTransportRequest,
  OutboundMcpClient,
} from "../../src/bots/mcp-client";
import { computeEffectivePollIntervalMs, McpTasksRuntime } from "../../src/bots/mcp-tasks";
import {
  createBotPlatformWiring,
  createRealAfControlBridgeAdapter,
} from "../../src/bots/p45-wiring/adapters";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import {
  MAX_BOT_MCP_FILE_HOSTS,
  McpFileBridge,
  McpFileBridgeError,
  redactMcpTarget,
  registerBotMcpFileHost,
} from "../../src/bots/runtime/file-bridge";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import {
  computeSkillPromotePayloadSha256,
  SkillStagingService,
} from "../../src/bots/runtime/skill-staging";
import { SkillCatalogStore } from "../../src/bots/scenarios/skill-catalog-store";
import { openDatabase } from "../../src/db/client";
import {
  ExtensionHost,
  evaluateCapabilityGate as evaluateExtCapabilityGate,
} from "../../src/extensions";
import { defineTool, ToolOutput } from "../../src/mcp/define";
import { createMcpHandler } from "../../src/mcp/endpoint";
import { ToolRegistry } from "../../src/mcp/registry";
import { McpTokenStore } from "../../src/mcp/tokens";
import type { AppServices } from "../../src/services/container";

function sha256Hex(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
}

function loadWireFixture(version: "2025-11-25" | "2026-07-28"): Record<string, unknown> {
  const path = resolve(import.meta.dirname, `../fixtures/mcp-wire/${version}.json`);
  return JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown>;
}

function setupBotAndRun(
  opts: { autonomyLevel?: 0 | 1 | 2 | 3; runState?: "RUNNING" | "NEEDS_YOU" } = {},
) {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botStore = new BotStore(db);
  const bot = botStore.createBot({
    botId: "bot-mcp-1",
    slug: "mcp-worker",
    displayName: "MCP Worker",
    kind: "specialist",
    role: "ops",
    soulSha256: sha256Hex("soul-mcp-worker"),
    autonomyLevel: opts.autonomyLevel ?? 2,
    execTier: 1,
  }).bot;
  const vault = new MemoryArtifactVault();
  const runtime = new BotRunRuntime(db, {
    vault,
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  const runId = "run-mcp-1";
  runtime.createRun({
    runId,
    botId: bot.botId,
    domain: "custom",
    chainId: "chain-mcp-1",
    rootPrincipal: "owner-1",
    taint: false,
    authorityCeiling: bot.autonomyLevel,
    policyEpoch: bot.policyEpoch,
  });
  runtime.transitionRun(runId, opts.runState ?? "RUNNING", { reasonCode: "test_start" });
  return { opened, db, botStore, bot, runtime, runId };
}

describe("Dual MCP Client, Durable Tasks Runtime, Skill Staging & File Bridge", () => {
  it("normalizes 2025-11-25 and 2026-07-28 wire fixtures verbatim (O5)", async () => {
    const fix2025 = loadWireFixture("2025-11-25") as {
      tasks: {
        createResponse: unknown;
        resultResponse: unknown;
      };
      skills: {
        resourcesReadRequest: { uri: string };
        resourcesReadResponse: unknown;
      };
      files: {
        capabilityAdvertised: boolean;
        expectedGateMode: string;
      };
    };
    const fix2026 = loadWireFixture("2026-07-28") as {
      tasks: {
        createResponse: unknown;
        inputRequiredResponse: unknown;
        updateRequest: { taskId: string; inputResponses: Record<string, unknown> };
        completeResponse: unknown;
      };
      skills: {
        discoverCapabilities: Record<string, unknown>;
        getResponse: McpSkillManifestWire;
      };
      files: {
        uploadRequiredResponse: McpFileUploadRequiredWire;
        downloadMeta: Record<string, unknown>;
      };
    };

    const requests: McpTransportRequest[] = [];
    const transport: McpTransport = {
      async send(req) {
        requests.push(req);
        if (req.serverId === "srv-2025") {
          if (req.method === "tools/call") return fix2025.tasks.createResponse;
          if (req.method === "tasks/result") return fix2025.tasks.resultResponse;
          if (req.method === "resources/read") return fix2025.skills.resourcesReadResponse;
        }
        if (req.serverId === "srv-2026") {
          if (req.method === "server/discover") return fix2026.skills.discoverCapabilities;
          if (req.method === "tools/call" && req.mcpName === "upload_tool") {
            return fix2026.files.uploadRequiredResponse;
          }
          if (req.method === "tools/call" && req.mcpName === "download_tool") {
            return {
              content: [{ type: "text", text: "ok" }],
              isError: false,
              _meta: fix2026.files.downloadMeta,
            };
          }
          if (req.method === "tools/call") return fix2026.tasks.createResponse;
          if (req.method === "tasks/get") return fix2026.tasks.completeResponse;
          if (req.method === "tasks/update") return fix2026.tasks.inputRequiredResponse;
          if (req.method === "skills/get") return fix2026.skills.getResponse;
          if (req.method === "resources/directory/read") {
            return { contents: [{ uri: "skill://remote/pr-review/references/a.md", text: "ref" }] };
          }
        }
        throw new Error(`unexpected ${req.serverId} ${req.method}`);
      },
    };

    const client = new OutboundMcpClient(transport, [
      { serverId: "srv-2025", protocolVersion: "2025-11-25", sessionId: "sess-25" },
      { serverId: "srv-2026", protocolVersion: "2026-07-28", sessionId: "sess-26" },
    ]);

    expect(() => CreateTaskResultSchema.parse(fix2025.tasks.createResponse)).not.toThrow();
    const t25 = await client.callTool({
      serverId: "srv-2025",
      toolName: "diag_tool",
      arguments: {},
    });
    expect(t25.kind).toBe("task");
    if (t25.kind === "task") {
      expect(t25.task.taskId).toBe("task-2025-001");
      expect(t25.task.ttlMs).toBe(60000);
      expect(t25.task.pollIntervalMs).toBe(1000);
    }
    const r25 = await client.tasksResult({ serverId: "srv-2025", taskId: "task-2025-001" });
    expect(r25.status).toBe("completed");
    expect(r25.isError).toBe(false);

    const read25 = await client.resourcesRead({
      serverId: "srv-2025",
      uri: fix2025.skills.resourcesReadRequest.uri,
    });
    expect(read25.contents[0]?.text).toContain("Status Brief");

    await expect(
      client.resourcesDirectoryRead({ serverId: "srv-2026", uri: "skill://remote/pr-review" }),
    ).rejects.toThrow(/directory_read_not_supported/);

    const caps26 = await client.discover("srv-2026");
    const dir26 = await client.resourcesDirectoryRead({
      serverId: "srv-2026",
      uri: "skill://remote/pr-review",
    });
    expect(dir26.contents).toHaveLength(1);

    const t26 = await client.callTool({
      serverId: "srv-2026",
      toolName: "compliance_tool",
      arguments: {},
    });
    expect(t26.kind).toBe("task");
    if (t26.kind === "task") {
      expect(t26.task.taskId).toBe("task-2026-001");
      expect(t26.task.ttlMs).toBe(120000);
      expect(t26.task.pollIntervalMs).toBe(1500);
    }

    const done26 = await client.tasksGet({ serverId: "srv-2026", taskId: "task-2026-001" });
    expect(done26.ttlMs).toBeNull();
    expect(done26.status).toBe("completed");

    const skill26 = await client.skillsGet({
      serverId: "srv-2026",
      uri: "skill://remote/pr-review/SKILL.md",
    });
    expect(skill26.isDynamic).toBe(false);
    expect(skill26.skill.name).toBe("pr-review");

    const uploadRes = await client.callTool({
      serverId: "srv-2026",
      toolName: "upload_tool",
      arguments: {},
    });
    expect(uploadRes.kind).toBe("upload_required");
    if (uploadRes.kind === "upload_required") {
      expect(uploadRes.uploadRequired.requestState).toBe("opaque-state-token-do-not-log");
      expect(uploadRes.uploadRequired.uploads[0]?.url).toBe(
        "https://uploads.example.com/presigned/1",
      );
    }

    const downloadRes = await client.callTool({
      serverId: "srv-2026",
      toolName: "download_tool",
      arguments: {},
    });
    expect(downloadRes.kind).toBe("complete");
    if (downloadRes.kind === "complete") {
      expect(downloadRes.downloads).toHaveLength(1);
      expect(downloadRes.downloads[0]?.url).toBe("https://downloads.example.com/report.md");
      expect(downloadRes.meta?.["io.modelcontextprotocol/files"]).toBeDefined();
    }

    const gate25 = evaluateCapabilityGate({
      capabilities: undefined,
      capability: "io.modelcontextprotocol/files",
      extension: {
        extensionId: "ext-mcp-files",
        shimId: "shim-files-1",
        capability: "io.modelcontextprotocol/files",
      },
      classBEnabled: true,
    });
    expect(gate25.mode).toBe(fix2025.files.expectedGateMode);

    const gateOff = evaluateCapabilityGate({
      capabilities: undefined,
      capability: "io.modelcontextprotocol/files",
      extension: {
        extensionId: "ext-mcp-files",
        shimId: "shim-files-1",
        capability: "io.modelcontextprotocol/files",
      },
      classBEnabled: false,
    });
    expect(gateOff).toEqual({
      mode: "unavailable",
      capability: "io.modelcontextprotocol/files",
      code: "capability_unavailable",
    });

    const gateNative = evaluateCapabilityGate({
      capabilities: caps26,
      capability: "io.modelcontextprotocol/skills",
      extension: null,
      classBEnabled: false,
    });
    expect(gateNative.mode).toBe("native");

    const disabledCap = {
      extensions: { "io.modelcontextprotocol/tasks": { enabled: false } },
    };
    expect(
      evaluateCapabilityGate({
        capabilities: disabledCap,
        capability: "io.modelcontextprotocol/tasks",
        extension: {
          extensionId: "ext-mcp-tasks",
          shimId: "mcp_tasks_polyfill",
          capability: "io.modelcontextprotocol/tasks",
        },
        classBEnabled: true,
      }),
    ).toMatchObject({ mode: "extension", capability: "io.modelcontextprotocol/tasks" });
    expect(
      evaluateExtCapabilityGate({
        discovered: { capabilities: disabledCap },
        capability: "io.modelcontextprotocol/tasks",
        extensions: new Map(),
      }),
    ).toEqual({
      mode: "unavailable",
      capability: "io.modelcontextprotocol/tasks",
      code: "capability_unavailable",
    });

    const sentHeaders: Array<Record<string, string>> = [];
    const httpTransport = new HttpMcpTransport({
      resolveEndpoint: () => ({ url: "https://mcp.example.com/rpc" }),
      fetchFn: (async (url, init) => {
        sentHeaders.push((init?.headers ?? {}) as Record<string, string>);
        const reqBody = JSON.parse(String(init?.body ?? "{}")) as {
          method?: string;
          id?: unknown;
        };
        if (String(url).includes("/sse")) {
          return new Response(
            `event: message\ndata: ${JSON.stringify({
              jsonrpc: "2.0",
              id: reqBody.id ?? 1,
              result: {
                resultType: "task",
                taskId: "task-sse-1",
                status: "working",
                ttlMs: 30_000,
              },
            })}\n\n`,
            {
              status: 200,
              headers: { "content-type": "text/event-stream" },
            },
          );
        }
        return new Response(
          JSON.stringify({ jsonrpc: "2.0", id: reqBody.id ?? 1, result: { skills: [] } }),
          {
            status: 200,
            headers: { "content-type": "application/json" },
          },
        );
      }) as typeof fetch,
    });
    const httpClient = new OutboundMcpClient(httpTransport, [
      { serverId: "srv-http", protocolVersion: "2026-07-28", sessionId: "sess-hdr" },
    ]);
    await httpClient.skillsList("srv-http");
    expect(sentHeaders[0]?.["mcp-protocol-version"]).toBe("2026-07-28");
    expect(sentHeaders[0]?.["mcp-session-id"]).toBe("sess-hdr");
    expect(sentHeaders[0]?.["mcp-method"]).toBe("skills/list");
    expect(sentHeaders[0]?.accept).toContain("application/json");
    expect(sentHeaders[0]?.accept).toContain("text/event-stream");

    httpClient.registerServer({
      serverId: "srv-sse",
      protocolVersion: "2026-07-28",
      url: "https://mcp.example.com/sse",
      capabilities: {
        extensions: { "io.modelcontextprotocol/tasks": {} },
      },
    });
    expect(httpClient.getServerCapabilities("srv-sse")).toEqual({
      extensions: { "io.modelcontextprotocol/tasks": {} },
    });
    const sseTask = await httpClient.tasksGet({ serverId: "srv-sse", taskId: "task-sse-1" });
    expect(sseTask.taskId).toBe("task-sse-1");
    expect(sentHeaders[1]?.["mcp-name"]).toBe("task-sse-1");
    expect(sentHeaders[1]?.["mcp-method"]).toBe("tasks/get");

    const serverDbConn = openDatabase(":memory:");
    const srvTokens = new McpTokenStore(serverDbConn.db);
    const srvBearer = srvTokens.mint({ role: "agent", sessionId: "sess-rt", projectId: "proj-rt" });
    const roundtripTool = defineTool({
      name: "echo_meta_tool",
      description: "Returns ToolOutput with _meta",
      roles: ["agent"],
      scope: "global",
      input: z.object({ value: z.string() }).strict(),
      handler: async (args) =>
        new ToolOutput(`echo:${args.value}`, [], {
          _meta: {
            "io.modelcontextprotocol/files": {
              downloads: [{ uri: "file://echo.txt", mimeType: "text/plain" }],
            },
          },
        }),
    });
    const roundtripRegistry = new ToolRegistry([roundtripTool], {} as AppServices);
    const srvBotStore = new BotStore(serverDbConn.client);
    const srvBot = srvBotStore.createBot({
      botId: "bot-rt-1",
      slug: "rt-worker",
      displayName: "RT Worker",
      kind: "specialist",
      role: "ops",
      soulSha256: sha256Hex("soul-rt"),
      autonomyLevel: 2,
      execTier: 1,
    }).bot;
    const srvRuntime = new BotRunRuntime(serverDbConn.client, {
      vault: new MemoryArtifactVault(),
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    const srvRunId = "run-rt-1";
    srvRuntime.createRun({
      runId: srvRunId,
      botId: srvBot.botId,
      domain: "custom",
      chainId: "chain-rt-1",
      rootPrincipal: "owner-1",
      taint: false,
      authorityCeiling: 2,
      policyEpoch: srvBot.policyEpoch,
    });
    srvRuntime.transitionRun(srvRunId, "RUNNING", { reasonCode: "rt_start" });
    const upstreamTaskMock = new OutboundMcpClient(
      {
        async send(req) {
          if (req.method === "tasks/update") {
            return {
              resultType: "task",
              taskId: String(req.params.taskId),
              status: "working",
              ttlMs: 12_000,
              pollIntervalMs: 300,
            };
          }
          if (req.method === "tasks/get") {
            return {
              resultType: "complete",
              taskId: String(req.params.taskId),
              status: "completed",
              ttlMs: null,
              isError: false,
              content: [{ type: "text", text: "remote done" }],
            };
          }
          if (req.method === "tasks/cancel") {
            return {
              resultType: "complete",
              taskId: String(req.params.taskId),
              status: "cancelled",
              ttlMs: null,
            };
          }
          throw new Error(`unexpected ${req.method}`);
        },
      },
      [{ serverId: "srv-loopback", protocolVersion: "2026-07-28" }],
    );
    const srvTasksRt = new McpTasksRuntime({
      db: serverDbConn.client,
      mcpClient: upstreamTaskMock,
    });
    await srvTasksRt.startTaskFromToolResult({
      serverId: "srv-loopback",
      botId: srvBot.botId,
      runId: srvRunId,
      stepId: "step-rt-1",
      toolName: "echo_meta_tool",
      routeMode: "native",
      task: {
        protocolVersion: "2026-07-28",
        resultType: "task",
        taskId: "t-rt-2026",
        status: "input_required",
        statusMessage: "need approval",
        createdAt: null,
        lastUpdatedAt: null,
        ttlMs: 12000,
        pollIntervalMs: 300,
        inputRequests: [{ key: "confirm_rt", prompt: "Approve?" }],
      },
    });
    const rtApproval = srvTasksRt.createTaskInputApproval({
      serverId: "srv-loopback",
      taskId: "t-rt-2026",
      inputResponses: { confirm_rt: "approved" },
    });
    approveRequestRecord(serverDbConn.client, rtApproval.approvalId, {
      approvedBy: "owner-1",
      channel: "desktop",
      paired: true,
      biometricVerified: true,
      nowMs: Date.now(),
    });
    const rtExtHost = new ExtensionHost({
      mcpTasksRuntime: srvTasksRt,
      ports: {
        skillGate: {
          listSkills: async () => [{ uri: "skill://remote/demo/SKILL.md", name: "demo" }],
          readSkillResource: async (input) => ({
            contents: [{ uri: String(input.uri ?? ""), text: "demo skill body" }],
          }),
        },
      },
    });
    await rtExtHost.init();
    const mcpHandler = createMcpHandler({
      tokens: srvTokens,
      registry: roundtripRegistry,
      extensionHost: rtExtHost,
    });
    const httpSrv = createServer(async (req, res) => {
      const chunks: Buffer[] = [];
      for await (const chunk of req) chunks.push(Buffer.from(chunk));
      const reqHeaders = new Headers();
      for (const [k, v] of Object.entries(req.headers)) {
        if (typeof v === "string") reqHeaders.set(k, v);
      }
      const webRes = await mcpHandler(
        new Request(`http://127.0.0.1${req.url ?? "/mcp"}`, {
          method: req.method,
          headers: reqHeaders,
          body: req.method === "POST" ? Buffer.concat(chunks) : undefined,
        }),
      );
      res.statusCode = webRes.status;
      webRes.headers.forEach((v, k) => {
        res.setHeader(k, v);
      });
      res.end(Buffer.from(await webRes.arrayBuffer()));
    });
    await new Promise<void>((resolveListen) => httpSrv.listen(0, "127.0.0.1", resolveListen));
    let sseStreamCancelCount = 0;
    const sseSrv = createServer(async (req, res) => {
      const chunks: Buffer[] = [];
      for await (const chunk of req) chunks.push(Buffer.from(chunk));
      const rpc = JSON.parse(Buffer.concat(chunks).toString("utf8")) as { id: number | string };
      if (req.url === "/sse-infinite") {
        res.statusCode = 200;
        res.setHeader("content-type", "text/event-stream");
        res.write(
          `event: message\ndata: ${JSON.stringify({ jsonrpc: "2.0", id: 999999, result: { wrong: true } })}\n\n`,
        );
        res.write(
          `event: message\ndata: ${JSON.stringify({ jsonrpc: "2.0", id: rpc.id, result: { ok: true, matchedId: rpc.id } })}\n\n`,
        );
        res.on("close", () => {
          sseStreamCancelCount += 1;
        });
        return;
      }
      if (req.url === "/sse-mismatch") {
        res.statusCode = 200;
        res.setHeader("content-type", "text/event-stream");
        res.end(
          `event: message\ndata: ${JSON.stringify({ jsonrpc: "2.0", id: 888888, result: { wrong: true } })}\n\n`,
        );
        return;
      }
      res.statusCode = 200;
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ jsonrpc: "2.0", id: 777777, result: { wrong: true } }));
    });
    await new Promise<void>((resolveListen) => sseSrv.listen(0, "127.0.0.1", resolveListen));
    try {
      const addr = httpSrv.address() as { port: number };
      const endpointUrl = `http://127.0.0.1:${addr.port}/mcp`;
      const sseAddr = sseSrv.address() as { port: number };
      const sseBaseUrl = `http://127.0.0.1:${sseAddr.port}`;

      const sdkTransport = new StreamableHTTPClientTransport(new URL(endpointUrl), {
        requestInit: { headers: { authorization: `Bearer ${srvBearer}` } },
      });
      const sdkClient = new Client({ name: "sdk-roundtrip", version: "1.0.0" });
      await sdkClient.connect(sdkTransport);
      const sdkCall = await sdkClient.callTool({
        name: "echo_meta_tool",
        arguments: { value: "sdk-ok" },
      });
      expect((sdkCall as { _meta?: Record<string, unknown> })._meta).toMatchObject({
        "io.modelcontextprotocol/files": {
          downloads: [{ uri: "file://echo.txt", mimeType: "text/plain" }],
        },
      });
      await sdkTransport.close();

      const outboundTransport = new HttpMcpTransport({
        resolveEndpoint: (srvId) => {
          if (srvId === "srv-sse-inf") {
            return { url: `${sseBaseUrl}/sse-infinite` };
          }
          if (srvId === "srv-sse-bad") {
            return { url: `${sseBaseUrl}/sse-mismatch` };
          }
          if (srvId === "srv-json-bad") {
            return { url: `${sseBaseUrl}/json-mismatch` };
          }
          return {
            url: endpointUrl,
            headers: { authorization: `Bearer ${srvBearer}` },
          };
        },
      });
      const outbound = new OutboundMcpClient(outboundTransport);
      outbound.registerServer({
        serverId: "srv-loopback",
        protocolVersion: "2026-07-28",
        sessionId: "sess-loopback",
        url: endpointUrl,
        headers: { authorization: `Bearer ${srvBearer}` },
        capabilities: { extensions: { "io.modelcontextprotocol/tasks": {} } },
      });
      outbound.registerServer({
        serverId: "srv-sse-inf",
        protocolVersion: "2026-07-28",
        url: `${sseBaseUrl}/sse-infinite`,
      });
      outbound.registerServer({
        serverId: "srv-sse-bad",
        protocolVersion: "2026-07-28",
        url: `${sseBaseUrl}/sse-mismatch`,
      });
      outbound.registerServer({
        serverId: "srv-json-bad",
        protocolVersion: "2026-07-28",
        url: `${sseBaseUrl}/json-mismatch`,
      });

      const discoveredCaps = await outbound.discover("srv-loopback");
      expect(discoveredCaps.tasks).toBeDefined();

      const loopbackCall = await outbound.callTool({
        serverId: "srv-loopback",
        toolName: "echo_meta_tool",
        arguments: { value: "outbound-ok" },
      });
      expect(loopbackCall.kind).toBe("complete");
      if (loopbackCall.kind === "complete") {
        expect(loopbackCall.meta?.["io.modelcontextprotocol/files"]).toBeDefined();
      }
      const loopbackTask = await outbound.tasksGet({
        serverId: "srv-loopback",
        taskId: "t-rt-2026",
      });
      expect(loopbackTask.taskId).toBe("t-rt-2026");
      expect(loopbackTask.status).toBe("input_required");

      const listRes = (await outboundTransport.send({
        serverId: "srv-loopback",
        protocolVersion: "2026-07-28",
        method: "tasks/list",
        params: {},
      })) as { tasks: Array<{ taskId: string }> };
      expect(listRes.tasks.some((t) => t.taskId === "t-rt-2026")).toBe(true);

      const deniedHttpUpdate = (await outboundTransport.send({
        serverId: "srv-loopback",
        protocolVersion: "2026-07-28",
        method: "tasks/update",
        params: {
          serverId: "srv-loopback",
          taskId: "t-rt-2026",
          inputResponses: { confirm_rt: "approved" },
        },
      })) as { ok: boolean; code?: string };
      expect(deniedHttpUpdate.ok).toBe(false);
      expect(deniedHttpUpdate.code).toBe("approval_required");

      const allowedHttpUpdate = (await outboundTransport.send({
        serverId: "srv-loopback",
        protocolVersion: "2026-07-28",
        method: "tasks/update",
        params: {
          serverId: "srv-loopback",
          taskId: "t-rt-2026",
          approvalId: rtApproval.approvalId,
          policyEpoch: srvBot.policyEpoch,
          inputResponses: { confirm_rt: "approved" },
        },
      })) as { ok: boolean };
      expect(allowedHttpUpdate.ok).toBe(true);

      const skillsListHttp = (await outbound.skillsList("srv-loopback")) as unknown[];
      expect(skillsListHttp.length).toBe(1);
      const readHttp = await outbound.resourcesRead({
        serverId: "srv-loopback",
        uri: "skill://remote/demo/SKILL.md",
      });
      expect(readHttp.contents[0]?.text).toBe("demo skill body");

      const infSseRes = (await outboundTransport.send({
        serverId: "srv-sse-inf",
        protocolVersion: "2026-07-28",
        method: "tools/list",
        params: {},
      })) as { ok: boolean; matchedId: number };
      expect(infSseRes.ok).toBe(true);
      await new Promise<void>((r) => setTimeout(r, 25));
      expect(sseStreamCancelCount).toBeGreaterThanOrEqual(1);

      await expect(
        outboundTransport.send({
          serverId: "srv-sse-bad",
          protocolVersion: "2026-07-28",
          method: "tools/list",
          params: {},
        }),
      ).rejects.toMatchObject({ code: "upstream_error" });

      await expect(
        outboundTransport.send({
          serverId: "srv-json-bad",
          protocolVersion: "2026-07-28",
          method: "tools/list",
          params: {},
        }),
      ).rejects.toMatchObject({ code: "upstream_error" });
    } finally {
      await new Promise<void>((resolveClose) => httpSrv.close(() => resolveClose()));
      await new Promise<void>((resolveClose) => sseSrv.close(() => resolveClose()));
      serverDbConn.close();
    }
  });

  it("enforces poll batch <= 25, B02 approval binding, B03 bounded poll timeout, and O6 real close+reopen normal startup reconcile", async () => {
    const workDir = mkdtempSync(join(tmpdir(), "afdesk-mcp-o6-"));
    const dbPath = join(workDir, "agentflow.db");
    let opened = openDatabase(dbPath);
    try {
      const db = opened.client;
      const botStore = new BotStore(db);
      const bot = botStore.createBot({
        botId: "bot-mcp-1",
        slug: "mcp-worker",
        displayName: "MCP Worker",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-mcp-worker"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;
      const vault = new MemoryArtifactVault();
      const runtime = new BotRunRuntime(db, {
        vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      const runId = "run-mcp-1";
      runtime.createRun({
        runId,
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-mcp-1",
        rootPrincipal: "owner-1",
        taint: false,
        authorityCeiling: bot.autonomyLevel,
        policyEpoch: bot.policyEpoch,
      });
      runtime.transitionRun(runId, "RUNNING", { reasonCode: "test_start" });

      let nowMs = 1_000_000;
      const calls: Array<{ method: string; taskId: string }> = [];
      let remotePhase: "working" | "input_required" | "after_crash_working" | "completed" =
        "working";
      let throwOnExpiryCheck = false;
      let hangTaskId: string | null = null;
      let abortedCount = 0;

      const makeClient = () =>
        new OutboundMcpClient(
          {
            async send(req) {
              const taskId = String(req.params.taskId ?? "");
              calls.push({ method: req.method, taskId });
              if (req.method === "tasks/get") {
                if (hangTaskId && taskId === hangTaskId) {
                  return await new Promise<never>((_resolve, reject) => {
                    req.signal?.addEventListener(
                      "abort",
                      () => {
                        abortedCount += 1;
                        reject(new Error("aborted"));
                      },
                      { once: true },
                    );
                  });
                }
                if (throwOnExpiryCheck) {
                  throw new Error("remote unreachable");
                }
                if (remotePhase === "working") {
                  return {
                    resultType: "task",
                    taskId,
                    status: "working",
                    ttlMs: 10_000,
                    pollIntervalMs: 300,
                  };
                }
                if (remotePhase === "input_required") {
                  return {
                    resultType: "task",
                    taskId,
                    status: "input_required",
                    ttlMs: 10_000,
                    inputRequests: [{ key: "confirm_scope", prompt: "Approve?" }],
                  };
                }
                if (remotePhase === "after_crash_working") {
                  return {
                    resultType: "task",
                    taskId,
                    status: "working",
                    ttlMs: 10_000,
                    pollIntervalMs: 100,
                  };
                }
                return {
                  resultType: "complete",
                  taskId,
                  status: "completed",
                  ttlMs: null,
                  isError: false,
                  content: [{ type: "text", text: "done" }],
                };
              }
              if (req.method === "tasks/update") {
                return {
                  resultType: "task",
                  taskId,
                  status: "working",
                  ttlMs: 10_000,
                };
              }
              throw new Error(`unexpected ${req.method}`);
            },
          },
          [{ serverId: "srv-a", protocolVersion: "2026-07-28" }],
        );

      const tasksRt = new McpTasksRuntime({
        db,
        mcpClient: makeClient(),
        localPollIntervalMs: 400,
        pollRequestTimeoutMs: 50,
        now: () => nowMs,
      });

      expect(computeEffectivePollIntervalMs(100, 100)).toBe(250);
      expect(computeEffectivePollIntervalMs(null, 500)).toBe(500);
      expect(computeEffectivePollIntervalMs(1200, 500)).toBe(1200);

      for (let i = 0; i < 30; i += 1) {
        await tasksRt.startTaskFromToolResult({
          serverId: "srv-a",
          botId: bot.botId,
          runId,
          stepId: `step-${i}`,
          toolName: "batch_tool",
          routeMode: "native",
          task: {
            protocolVersion: "2026-07-28",
            resultType: "task",
            taskId: `t-${i}`,
            status: "working",
            statusMessage: null,
            createdAt: null,
            lastUpdatedAt: null,
            ttlMs: 60_000,
            pollIntervalMs: 200,
          },
        });
      }

      const driver = new P45RunDriver({
        db,
        clock: { nowMs: () => nowMs },
        mcpTasksRuntime: tasksRt,
        pollIntervalMs: 400,
      });

      nowMs += 500;
      const d1 = await driver.drainOnce();
      expect(d1.polledMcpTasks).toBe(25);

      const t0 = tasksRt.store.getTask("srv-a", "t-0");
      expect(t0?.effectivePollIntervalMs).toBe(400);

      remotePhase = "input_required";
      nowMs += 1_000;
      await driver.drainOnce();
      const inputTask = tasksRt.store.getTask("srv-a", "t-1");
      expect(inputTask?.status).toBe("input_required");
      expect(inputTask?.needsYouCardId).toBeTruthy();

      const apr = tasksRt.createTaskInputApproval({
        serverId: "srv-a",
        taskId: "t-1",
        inputResponses: { confirm_scope: "approved" },
      });

      const aprRow = db
        .prepare("SELECT approval_id, tainted FROM bot_approvals WHERE approval_id = ?")
        .get(apr.approvalId) as { approval_id: string; tainted: number };
      expect(aprRow.tainted).toBe(1);

      approveRequestRecord(db, apr.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });

      const unGated = await tasksRt.updateTaskGated({
        serverId: "srv-a",
        taskId: "t-1",
        inputResponses: { confirm_scope: "approved" },
      });
      expect(unGated).toEqual({ ok: false, code: "approval_required" });

      const badAnswer = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "tampered" },
      });
      expect(badAnswer).toEqual({ ok: false, code: "not_consumable" });

      const badKey = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        policyEpoch: bot.policyEpoch,
        inputResponses: { wrong_key: "approved" },
      });
      expect(badKey).toEqual({ ok: false, code: "invalid_input_keys" });

      const badOwner = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        botId: "other-bot",
        runId,
        stepId: "step-1",
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "approved" },
      });
      expect(badOwner).toEqual({ ok: false, code: "task_owner_mismatch" });

      const badCard = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        needsYouCardId: "wrong-card-id",
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "approved" },
      });
      expect(badCard).toEqual({ ok: false, code: "needs_you_card_mismatch" });

      const badAction = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        action: "other_action",
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "approved" },
      });
      expect(badAction).toEqual({ ok: false, code: "not_consumable" });

      const badEpoch = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        policyEpoch: bot.policyEpoch + 1,
        inputResponses: { confirm_scope: "approved" },
      });
      expect(badEpoch).toEqual({ ok: false, code: "epoch_mismatch" });

      const crashRes = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        botId: bot.botId,
        runId,
        stepId: "step-1",
        needsYouCardId: inputTask?.needsYouCardId ?? undefined,
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "approved" },
        simulateCrashBeforeAck: true,
      });
      expect(crashRes.ok).toBe(false);
      if (!crashRes.ok) {
        expect(crashRes.code).toBe("reconcile_required");
      }

      const crashedTask = tasksRt.store.getTask("srv-a", "t-1");
      expect(crashedTask?.sendIntentState).toBe("reconcile_required");

      await tasksRt.startTaskFromToolResult({
        serverId: "srv-a",
        botId: bot.botId,
        runId,
        stepId: "step-null-ttl",
        toolName: "null_ttl_tool",
        routeMode: "native",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-null-ttl",
          status: "working",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: null,
        },
      });
      db.prepare(
        "UPDATE bot_mcp_tasks SET send_intent_state = 'pending', send_intent_id = 'intent-stale' WHERE server_id = 'srv-a' AND task_id = 't-2'",
      ).run();

      opened.close();
      opened = openDatabase(dbPath);
      const reopenedDb = opened.client;

      calls.length = 0;
      remotePhase = "after_crash_working";
      const restartedTasksRt = new McpTasksRuntime({
        db: reopenedDb,
        mcpClient: makeClient(),
        localPollIntervalMs: 400,
        pollRequestTimeoutMs: 50,
        now: () => nowMs,
      });
      expect(restartedTasksRt.store.getTask("srv-a", "t-2")?.sendIntentState).toBe(
        "reconcile_required",
      );

      const replayAfterRestart = await restartedTasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "approved" },
      });
      expect(replayAfterRestart).toEqual({ ok: false, code: "reconcile_required" });

      const restartedDriver = new P45RunDriver({
        db: reopenedDb,
        clock: { nowMs: () => nowMs },
        mcpTasksRuntime: restartedTasksRt,
      });
      const recRes = await restartedDriver.drainOnce();
      expect(recRes.polledMcpTasks).toBeGreaterThanOrEqual(3);
      expect(calls.some((c) => c.method === "tasks/get" && c.taskId === "t-1")).toBe(true);
      expect(calls.some((c) => c.method === "tasks/get" && c.taskId === "t-2")).toBe(true);
      expect(calls.some((c) => c.method === "tasks/get" && c.taskId === "t-null-ttl")).toBe(true);
      expect(calls.some((c) => c.method === "tasks/update")).toBe(false);
      expect(calls.some((c) => c.method === "tools/call")).toBe(false);

      const reconciled = restartedTasksRt.store.getTask("srv-a", "t-1");
      expect(reconciled?.sendIntentState).toBe("acked");
      expect(reconciled?.status).toBe("working");

      const replayConsumed = await restartedTasksRt.updateTaskGated({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: apr.approvalId,
        policyEpoch: bot.policyEpoch,
        inputResponses: { confirm_scope: "approved" },
      });
      expect(replayConsumed).toEqual({ ok: false, code: "task_not_input_required" });

      hangTaskId = "t-2";
      nowMs += 600;
      const boundedDrain = await restartedDriver.drainOnce();
      expect(abortedCount).toBeGreaterThanOrEqual(1);
      expect(boundedDrain.polledMcpTasks).toBeGreaterThanOrEqual(1);
      hangTaskId = null;

      remotePhase = "completed";
      nowMs += 1_000;
      await restartedDriver.drainOnce();
      const doneTask = restartedTasksRt.store.getTask("srv-a", "t-1");
      expect(doneTask?.status).toBe("completed");
      expect(doneTask?.terminalAt).not.toBeNull();

      const lateApplied = restartedTasksRt.store.applyPollUpdateIfNonTerminal({
        serverId: "srv-a",
        taskId: "t-1",
        status: "working",
        statusMessage: "late",
        remotePollIntervalMs: 250,
        effectivePollIntervalMs: 400,
        nextPollAt: nowMs + 400,
        inputRequestsJson: null,
        needsYouCardId: null,
        sendIntentState: "acked",
        resultSha256: null,
        resultIsError: false,
        errorJson: null,
        nowMs: nowMs + 10,
      });
      expect(lateApplied).toBe(false);
      expect(restartedTasksRt.store.getTask("srv-a", "t-1")?.status).toBe("completed");

      const expTask = await restartedTasksRt.startTaskFromToolResult({
        serverId: "srv-a",
        botId: bot.botId,
        runId,
        stepId: "step-exp",
        toolName: "exp_tool",
        routeMode: "native",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-exp",
          status: "working",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: 100,
          pollIntervalMs: 250,
        },
      });
      expect(expTask.expiresAt).toBe(nowMs + 100);
      throwOnExpiryCheck = true;
      nowMs += 500;
      await restartedDriver.drainOnce();
      const expiredFailed = restartedTasksRt.store.getTask("srv-a", "t-exp");
      expect(expiredFailed?.status).toBe("failed");
      expect(expiredFailed?.errorJson).toContain("task_expired_unreachable");

      let seqRound: 1 | 2 | "done" = 1;
      let seqGetFailOnce = false;
      const seqClient = new OutboundMcpClient(
        {
          async send(req) {
            if (req.method === "tasks/update") {
              return {
                resultType: "task",
                taskId: String(req.params.taskId),
                status: "working",
                ttlMs: 10_000,
              };
            }
            if (req.method === "tasks/get") {
              if (seqGetFailOnce) {
                seqGetFailOnce = false;
                throw new Error("transient_get_error");
              }
              if (seqRound === 1) {
                seqRound = 2;
                return {
                  resultType: "task",
                  taskId: String(req.params.taskId),
                  status: "input_required",
                  ttlMs: 10_000,
                  inputRequests: [{ key: "round_two", prompt: "Confirm round 2?" }],
                };
              }
              return {
                resultType: "complete",
                taskId: String(req.params.taskId),
                status: "completed",
                ttlMs: null,
                isError: false,
                content: [{ type: "text", text: "multi-round ok" }],
              };
            }
            throw new Error(`unexpected ${req.method}`);
          },
        },
        [{ serverId: "srv-seq", protocolVersion: "2026-07-28" }],
      );
      const seqTasksRt = new McpTasksRuntime({
        db: reopenedDb,
        mcpClient: seqClient,
        localPollIntervalMs: 100,
        now: () => nowMs,
      });
      await seqTasksRt.startTaskFromToolResult({
        serverId: "srv-seq",
        botId: bot.botId,
        runId,
        stepId: "step-seq-1",
        toolName: "multi_round_tool",
        routeMode: "native",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-seq-1",
          status: "input_required",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: 30_000,
          pollIntervalMs: 100,
          inputRequests: [{ key: "round_one", prompt: "Confirm round 1?" }],
        },
      });
      const seqHost = new ExtensionHost({ mcpTasksRuntime: seqTasksRt });
      await seqHost.init();
      const nativeDenied = await seqHost.invokeExtension(
        "io.modelcontextprotocol/tasks",
        {
          protocolVersion: "2026-07-28",
          capabilities: { extensions: { "io.modelcontextprotocol/tasks": {} } },
        },
        {
          operation: "tasks/update",
          serverId: "srv-seq",
          taskId: "t-seq-1",
          inputResponses: { round_one: "yes" },
        },
      );
      expect(nativeDenied.ok).toBe(false);
      expect(nativeDenied.code).toBe("approval_required");

      const card1 = seqTasksRt.store.getTask("srv-seq", "t-seq-1")?.needsYouCardId ?? "";
      const aprR1 = seqTasksRt.createTaskInputApproval({
        serverId: "srv-seq",
        taskId: "t-seq-1",
        inputResponses: { round_one: "yes" },
      });
      approveRequestRecord(reopenedDb, aprR1.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });
      seqGetFailOnce = true;
      const r1Submit = await seqHost.invokeExtension(
        "io.modelcontextprotocol/tasks",
        {
          protocolVersion: "2026-07-28",
          capabilities: { extensions: { "io.modelcontextprotocol/tasks": {} } },
        },
        {
          operation: "tasks/update",
          serverId: "srv-seq",
          taskId: "t-seq-1",
          approvalId: aprR1.approvalId,
          policyEpoch: bot.policyEpoch,
          inputResponses: { round_one: "yes" },
        },
      );
      expect(r1Submit.ok).toBe(true);
      const afterR1Task = seqTasksRt.store.getTask("srv-seq", "t-seq-1");
      expect(afterR1Task?.sendIntentState).toBe("acked");
      expect(afterR1Task?.sendIntentInputKey).not.toBeNull();

      const r1SameKeyReplay = await seqTasksRt.submitTaskApprovalResponse({
        serverId: "srv-seq",
        taskId: "t-seq-1",
        approvalId: aprR1.approvalId,
        policyEpoch: bot.policyEpoch,
        inputResponses: { round_one: "yes" },
      });
      expect(r1SameKeyReplay.ok).toBe(false);

      nowMs += 500;
      const seqDriver = new P45RunDriver({
        db: reopenedDb,
        clock: { nowMs: () => nowMs },
        mcpTasksRuntime: seqTasksRt,
      });
      await seqDriver.drainOnce();
      const round2Task = seqTasksRt.store.getTask("srv-seq", "t-seq-1");
      expect(round2Task?.status).toBe("input_required");
      expect(round2Task?.sendIntentState).toBeNull();
      expect(round2Task?.needsYouCardId).toBeTruthy();
      expect(round2Task?.needsYouCardId).not.toBe(card1);

      const aprR2 = seqTasksRt.createTaskInputApproval({
        serverId: "srv-seq",
        taskId: "t-seq-1",
        inputResponses: { round_two: "yes" },
      });
      approveRequestRecord(reopenedDb, aprR2.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });
      const r2Submit = await seqTasksRt.submitTaskApprovalResponse({
        serverId: "srv-seq",
        taskId: "t-seq-1",
        approvalId: aprR2.approvalId,
        policyEpoch: bot.policyEpoch,
        inputResponses: { round_two: "yes" },
      });
      expect(r2Submit.ok).toBe(true);
      expect(seqTasksRt.store.getTask("srv-seq", "t-seq-1")?.status).toBe("completed");
    } finally {
      if (opened.client.isOpen) opened.close();
      rmSync(workDir, { recursive: true, force: true });
    }
  });

  it("handles E-Stop cooperative cancel once (O7, L5), preserves stop_requested_at across un-estop, L3 shim disappearance, and restore transition", async () => {
    const { opened, db, botStore, bot, runId } = setupBotAndRun();
    const o7HomeDir = mkdtempSync(join(tmpdir(), "afdesk-o7-home-"));
    try {
      const afDir = join(o7HomeDir, ".agent-flow");
      mkdirSync(afDir, { recursive: true });
      writeFileSync(join(afDir, "ledger.jsonl"), '{"event":"run.started"}\n', "utf8");
      writeFileSync(join(afDir, "control.jsonl"), '{"event":"control.init"}\n', "utf8");
      writeFileSync(join(afDir, "tools.lock.json"), '{"tools":[]}\n', "utf8");
      const afCallsLogPath = join(o7HomeDir, "af-calls.jsonl");

      const hashDirTree = (dir: string): string => {
        const entries = readdirSync(dir).sort();
        const h = createHash("sha256");
        for (const name of entries) {
          h.update(name, "utf8");
          h.update(readFileSync(join(dir, name)));
        }
        return h.digest("hex");
      };
      const initialAfTreeSha = hashDirTree(afDir);

      const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
        invoker: async (call) => {
          appendFileSync(
            afCallsLogPath,
            `${JSON.stringify({ kind: call.kind, argv: call.argv })}\n`,
            "utf8",
          );
          return {
            code: 0,
            stdout: JSON.stringify({ run_id: "af-run-o7-1" }),
            stderr: "",
          };
        },
        resolveRepoPath: () => o7HomeDir,
      });
      const delegationMgr = new AfDelegationManager({
        controlBridge,
        tamperGate,
        verifyOwnerApproval: async (req) => req.approvalId === "appr-o7-owner",
      });
      const delegationOut = await delegationMgr.delegate({
        botId: bot.botId,
        runId,
        stepId: "step-o7-af",
        repoId: "repo-o7",
        allowedRepoIds: ["repo-o7"],
        task: "Inspect o7 safety",
        acceptance: "No side effect on .agent-flow",
        taint: 0,
        autonomyLevel: 2,
        ownerApprovalId: "appr-o7-owner",
      });
      expect(delegationOut.outcome).toBe("submitted");

      let nowMs = 5_000_000;
      const cancelCalls: string[] = [];
      let estopped = false;
      let cancelShouldTimeout = false;
      let unconfRemoteCancelled = false;
      const client = new OutboundMcpClient(
        {
          async send(req) {
            if (req.method === "tasks/cancel") {
              cancelCalls.push(String(req.params.taskId));
              if (cancelShouldTimeout) {
                throw new Error("cancel_timeout");
              }
              return {
                resultType: "complete",
                taskId: String(req.params.taskId),
                status: "cancelled",
                ttlMs: null,
              };
            }
            if (req.method === "tasks/get") {
              if (String(req.params.taskId) === "t-unconf-stop" && unconfRemoteCancelled) {
                return {
                  resultType: "complete",
                  taskId: String(req.params.taskId),
                  status: "cancelled",
                  ttlMs: null,
                };
              }
              return {
                resultType: "task",
                taskId: String(req.params.taskId),
                status: "working",
                ttlMs: 60_000,
              };
            }
            throw new Error(`unexpected ${req.method}`);
          },
        },
        [{ serverId: "srv-estop", protocolVersion: "2026-07-28" }],
      );

      let shimAvailable = true;
      const tasksRt = new McpTasksRuntime({
        db,
        mcpClient: client,
        localPollIntervalMs: 250,
        isShimAvailable: () => shimAvailable,
        now: () => nowMs,
      });

      await tasksRt.startTaskFromToolResult({
        serverId: "srv-estop",
        botId: bot.botId,
        runId,
        stepId: "step-estop-1",
        toolName: "shim_tool",
        routeMode: "shim",
        shimId: "shim-tasks-1",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-estop-1",
          status: "working",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: 60_000,
        },
      });

      const driver = new P45RunDriver({
        db,
        estop: { isEstopped: () => estopped },
        clock: { nowMs: () => nowMs },
        mcpTasksRuntime: tasksRt,
        isShimAvailable: () => shimAvailable,
      });

      estopped = true;
      botStore.triggerEstop();
      const drainedDuringEstop = await driver.drainOnce();
      expect(drainedDuringEstop.polledMcpTasks).toBe(0);

      const estopRes = await driver.handleEstop();
      expect(estopRes?.cancelAttempted).toBe(1);
      expect(estopRes?.cancelSucceeded).toBe(1);
      expect(cancelCalls).toEqual(["t-estop-1"]);

      const estopResRepeat = await driver.handleEstop();
      expect(estopResRepeat?.cancelAttempted).toBe(0);
      expect(cancelCalls).toEqual(["t-estop-1"]);

      const stoppedRow = tasksRt.store.getTask("srv-estop", "t-estop-1");
      expect(stoppedRow?.status).toBe("stopped");
      expect(stoppedRow?.stopRequestedAt).not.toBeNull();
      expect(stoppedRow?.terminalAt).not.toBeNull();
      const runAfterEstop = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get(runId) as { state: string };
      expect(runAfterEstop.state).toBe("ESTOPPED");

      botStore.clearEstop({ clearedBy: "owner-1", channel: "desktop" });
      estopped = false;

      const rtUnconf = new BotRunRuntime(db, {
        vault: new MemoryArtifactVault(),
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });

      const runUnconfirmedId = "run-estop-unconfirmed";
      rtUnconf.createRun({
        runId: runUnconfirmedId,
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-unconf",
        rootPrincipal: "owner-1",
        taint: false,
        authorityCeiling: 2,
        policyEpoch: botStore.getBot(bot.botId)?.policyEpoch ?? 1,
      });
      rtUnconf.transitionRun(runUnconfirmedId, "RUNNING", { reasonCode: "start" });
      await tasksRt.startTaskFromToolResult({
        serverId: "srv-estop",
        botId: bot.botId,
        runId: runUnconfirmedId,
        stepId: "step-unconf",
        toolName: "shim_tool",
        routeMode: "native",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-unconf-stop",
          status: "working",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: 60_000,
        },
      });
      cancelShouldTimeout = true;
      estopped = true;
      delegationMgr.estop();
      botStore.triggerEstop();
      await driver.handleEstop();
      const unconfStopped = tasksRt.store.getTask("srv-estop", "t-unconf-stop");
      expect(unconfStopped?.stopRequestedAt).not.toBeNull();
      expect(unconfStopped?.remoteStopConfirmedAt).toBeNull();
      expect(unconfStopped?.terminalAt).toBeNull();

      botStore.clearEstop({ clearedBy: "owner-1", channel: "desktop" });
      estopped = false;
      cancelShouldTimeout = false;
      nowMs += 500;
      await driver.drainOnce();
      const stillWorkingStop = tasksRt.store.getTask("srv-estop", "t-unconf-stop");
      expect(stillWorkingStop?.terminalAt).toBeNull();
      expect(cancelCalls).toEqual(["t-estop-1", "t-unconf-stop"]);

      unconfRemoteCancelled = true;
      nowMs += 500;
      await driver.drainOnce();
      const confirmedAfterUnestop = tasksRt.store.getTask("srv-estop", "t-unconf-stop");
      expect(confirmedAfterUnestop?.status).toBe("stopped");
      expect(confirmedAfterUnestop?.remoteStopConfirmedAt).not.toBeNull();
      expect(confirmedAfterUnestop?.terminalAt).not.toBeNull();
      expect(cancelCalls).toEqual(["t-estop-1", "t-unconf-stop"]);

      const afLogLines = readFileSync(afCallsLogPath, "utf8")
        .split("\n")
        .filter((l) => l.trim().length > 0);
      expect(afLogLines.length).toBeGreaterThanOrEqual(1);
      expect(afLogLines.some((line) => line.includes('"start"'))).toBe(true);
      expect(afLogLines.some((line) => line.includes('"abort"'))).toBe(false);
      expect(hashDirTree(afDir)).toBe(initialAfTreeSha);

      const run2Id = "run-mcp-shim-gone";
      const rt = new BotRunRuntime(db, {
        vault: new MemoryArtifactVault(),
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      rt.createRun({
        runId: run2Id,
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-2",
        rootPrincipal: "owner-1",
        taint: false,
        authorityCeiling: 2,
        policyEpoch: botStore.getBot(bot.botId)?.policyEpoch ?? 1,
      });
      rt.transitionRun(run2Id, "RUNNING", { reasonCode: "start" });

      await tasksRt.startTaskFromToolResult({
        serverId: "srv-estop",
        botId: bot.botId,
        runId: run2Id,
        stepId: "step-shim-2",
        toolName: "shim_tool",
        routeMode: "shim",
        shimId: "shim-tasks-1",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-shim-gone",
          status: "working",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: 60_000,
        },
      });

      shimAvailable = false;
      nowMs += 500;
      const shimGoneRes = await driver.drainOnce();
      expect(shimGoneRes.polledMcpTasks).toBe(0);
      const run2State = db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(run2Id) as {
        state: string;
      };
      expect(run2State.state).toBe("NEEDS_YOU");
      expect(tasksRt.store.getTask("srv-estop", "t-shim-gone")?.errorJson).toContain(
        "capability_unavailable",
      );

      const run3Id = "run-restore-3";
      rt.createRun({
        runId: run3Id,
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-3",
        rootPrincipal: "owner-1",
        taint: false,
        authorityCeiling: 2,
        policyEpoch: botStore.getBot(bot.botId)?.policyEpoch ?? 1,
      });
      rt.transitionRun(run3Id, "RUNNING", { reasonCode: "start" });
      await tasksRt.startTaskFromToolResult({
        serverId: "srv-estop",
        botId: bot.botId,
        runId: run3Id,
        stepId: "step-restore-3",
        toolName: "restore_tool",
        routeMode: "native",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "t-restore-3",
          status: "working",
          statusMessage: null,
          createdAt: null,
          lastUpdatedAt: null,
          ttlMs: 60_000,
        },
      });
      const restoreRes = driver.reconcileMcpTasksOnRestore();
      expect(restoreRes?.updatedTasks).toBe(1);
      expect(restoreRes?.needsYouRuns).toBe(1);
      expect(tasksRt.store.getTask("srv-estop", "t-restore-3")?.sendIntentState).toBe(
        "reconcile_required",
      );
      expect(
        (db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(run3Id) as { state: string })
          .state,
      ).toBe("NEEDS_YOU");
    } finally {
      opened.close();
      rmSync(o7HomeDir, { recursive: true, force: true });
    }
  });

  it("stages skills safely, rejects bad digests, keeps dynamic/unapproved scripts inert, and enforces FileBridge + O4 canary redaction", async () => {
    const { opened, db, bot, runId } = setupBotAndRun();
    try {
      const skillMd =
        "---\nname: pr-review\ndescription: Review PRs safely\n---\nCheck diffs carefully.\n";
      const scriptSh = "#!/bin/sh\necho ok\n";
      const skillSha = sha256Hex(skillMd);
      const scriptSha = sha256Hex(scriptSh);
      let serveCorrupt = false;
      let dynamicMode = false;

      const mcpClient = new OutboundMcpClient(
        {
          async send(req) {
            if (req.method === "skills/get") {
              return {
                uri: "skill://remote/pr-review/SKILL.md",
                name: "pr-review",
                frontmatter: {},
                resources: dynamicMode
                  ? "dynamic"
                  : [
                      {
                        uri: "skill://remote/pr-review/SKILL.md",
                        digest: `sha256:${skillSha}`,
                        size: Buffer.byteLength(skillMd, "utf8"),
                      },
                      {
                        uri: "skill://remote/pr-review/scripts/run.sh",
                        digest: `sha256:${scriptSha}`,
                        size: Buffer.byteLength(scriptSh, "utf8"),
                      },
                    ],
              };
            }
            if (req.method === "resources/read") {
              const uri = String(req.params.uri);
              if (uri.endsWith("SKILL.md")) {
                return {
                  contents: [
                    {
                      uri,
                      text: serveCorrupt
                        ? skillMd.replace("safely", "unsafe")
                        : dynamicMode
                          ? skillMd.replace("carefully.", "dynamically.")
                          : skillMd,
                    },
                  ],
                };
              }
              return { contents: [{ uri, text: scriptSh }] };
            }
            throw new Error(`unexpected ${req.method}`);
          },
        },
        [{ serverId: "srv-skills", protocolVersion: "2026-07-28" }],
      );

      const staging = new SkillStagingService({ db, mcpClient });

      serveCorrupt = true;
      const badStage = await staging.stageAndVerifyFromMcp({
        botId: bot.botId,
        serverId: "srv-skills",
        skillUri: "skill://remote/pr-review/SKILL.md",
      });
      expect(badStage.ok).toBe(false);
      if (!badStage.ok) {
        expect(badStage.code).toBe("sha256_mismatch");
        expect(badStage.staged?.status).toBe("rejected");
      }

      serveCorrupt = false;
      const okStage = await staging.stageAndVerifyFromMcp({
        botId: bot.botId,
        serverId: "srv-skills",
        skillUri: "skill://remote/pr-review/SKILL.md",
      });
      expect(okStage.ok).toBe(true);
      if (!okStage.ok) return;
      expect(okStage.staged.status).toBe("verified");
      expect(
        staging.isSkillScriptRunnable({
          botId: bot.botId,
          skillId: "pr-review",
          relPath: "scripts/run.sh",
          treeSha256: okStage.staged.treeSha256,
          scriptSha256: scriptSha,
        }),
      ).toBe(false);

      const refReadsCount = (
        db.prepare("SELECT COUNT(*) AS cnt FROM bot_run_skill_ref_reads").get() as { cnt: number }
      ).cnt;
      expect(refReadsCount).toBe(0);

      const catalogStore = new SkillCatalogStore(db, { skipSchemaInit: true });
      const promoteSha = computeSkillPromotePayloadSha256({
        botId: okStage.staged.botId,
        serverId: okStage.staged.serverId,
        skillUri: okStage.staged.skillUri,
        manifestSha256: okStage.staged.manifestSha256,
        treeSha256: okStage.staged.treeSha256,
        skillId: "pr-review",
        gitCommit: "a".repeat(40),
        policyEpoch: bot.policyEpoch,
      });
      const apr = createApprovalRequestRecord(
        db,
        {
          botId: bot.botId,
          runId,
          actionId: "promote-skill",
          actionClass: "write_scoped",
          payloadSha256: promoteSha,
          ttlSec: 300,
        },
        Date.now(),
      );
      approveRequestRecord(db, apr.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs: Date.now(),
      });

      const badCommitPromote = staging.promoteStagedSkill({
        stagingId: okStage.staged.stagingId,
        approvalId: apr.approvalId,
        runId,
        skillId: "pr-review",
        gitCommit: "not-a-git-commit",
        policyEpoch: bot.policyEpoch,
      });
      expect(badCommitPromote).toEqual({ ok: false, code: "invalid_git_commit" });

      const wrongSkillIdPromote = staging.promoteStagedSkill({
        stagingId: okStage.staged.stagingId,
        approvalId: apr.approvalId,
        runId,
        skillId: "other-skill",
        gitCommit: "a".repeat(40),
        policyEpoch: bot.policyEpoch,
      });
      expect(wrongSkillIdPromote.ok).toBe(false);

      const aprStatusBeforeValid = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(apr.approvalId) as { status: string };
      expect(aprStatusBeforeValid.status).toBe("approved");

      const promoted = staging.promoteStagedSkill({
        stagingId: okStage.staged.stagingId,
        approvalId: apr.approvalId,
        runId,
        skillId: "pr-review",
        gitCommit: "a".repeat(40),
        policyEpoch: bot.policyEpoch,
      });
      expect(promoted.ok).toBe(true);

      catalogStore.recordScriptApproval({
        botId: bot.botId,
        skillId: "pr-review",
        relPath: "scripts/run.sh",
        treeSha256: okStage.staged.treeSha256,
        scriptSha256: scriptSha,
        approvalId: "apr-script-1",
        approvedAt: Date.now(),
      });
      expect(
        staging.isSkillScriptRunnable({
          botId: bot.botId,
          skillId: "pr-review",
          relPath: "scripts/run.sh",
          treeSha256: okStage.staged.treeSha256,
          scriptSha256: scriptSha,
        }),
      ).toBe(true);

      const secondAprForInvalidate = createApprovalRequestRecord(
        db,
        {
          botId: bot.botId,
          runId,
          actionId: "promote-skill-pending",
          actionClass: "write_scoped",
          payloadSha256: promoteSha,
          ttlSec: 300,
        },
        Date.now(),
      );
      approveRequestRecord(db, secondAprForInvalidate.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs: Date.now(),
      });
      const unrelatedWriteScopedApr = createApprovalRequestRecord(
        db,
        {
          botId: bot.botId,
          runId,
          actionId: "unrelated-write-scoped",
          actionClass: "write_scoped",
          payloadSha256: sha256Hex("unrelated-write-payload"),
          ttlSec: 300,
        },
        Date.now(),
      );
      approveRequestRecord(db, unrelatedWriteScopedApr.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs: Date.now(),
      });
      await staging.stageAndVerifyFromMcp({
        botId: bot.botId,
        serverId: "srv-skills",
        skillUri: "skill://remote/pr-review/SKILL.md",
        extraResourceUris: ["skill://remote/pr-review/scripts/run.sh"],
        runId,
        approvalId: secondAprForInvalidate.approvalId,
      });

      dynamicMode = true;
      const dynStage = await staging.stageAndVerifyFromMcp({
        botId: bot.botId,
        serverId: "srv-skills",
        skillUri: "skill://remote/pr-review/SKILL.md",
        extraResourceUris: ["skill://remote/pr-review/scripts/run.sh"],
        runId,
      });
      expect(dynStage.ok).toBe(true);
      if (!dynStage.ok) return;
      expect(dynStage.staged.isDynamic).toBe(true);

      const invalidatedRow = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(secondAprForInvalidate.approvalId) as { status: string };
      expect(invalidatedRow.status).toBe("void");
      const unrelatedRow = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(unrelatedWriteScopedApr.approvalId) as { status: string };
      expect(unrelatedRow.status).toBe("approved");

      const dynPromoteSha = computeSkillPromotePayloadSha256({
        botId: dynStage.staged.botId,
        serverId: dynStage.staged.serverId,
        skillUri: dynStage.staged.skillUri,
        manifestSha256: dynStage.staged.manifestSha256,
        treeSha256: dynStage.staged.treeSha256,
        skillId: "pr-review",
        gitCommit: "a".repeat(40),
        policyEpoch: bot.policyEpoch,
      });
      const aprDyn = createApprovalRequestRecord(
        db,
        {
          botId: bot.botId,
          runId,
          actionId: "promote-dyn-skill",
          actionClass: "write_scoped",
          payloadSha256: dynPromoteSha,
          ttlSec: 300,
        },
        Date.now(),
      );
      approveRequestRecord(db, aprDyn.approvalId, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs: Date.now(),
      });
      const dynPromoted = staging.promoteStagedSkill({
        stagingId: dynStage.staged.stagingId,
        approvalId: aprDyn.approvalId,
        runId,
        skillId: "pr-review",
        gitCommit: "a".repeat(40),
        policyEpoch: bot.policyEpoch,
      });
      expect(dynPromoted.ok).toBe(true);
      expect(
        staging.isSkillScriptRunnable({
          botId: bot.botId,
          skillId: "pr-review",
          relPath: "scripts/run.sh",
          treeSha256: dynStage.staged.treeSha256,
          scriptSha256: scriptSha,
        }),
      ).toBe(false);

      for (let i = 0; i < MAX_BOT_MCP_FILE_HOSTS; i += 1) {
        registerBotMcpFileHost(db, { botId: bot.botId, host: `host-${i}.example.com` });
      }
      expect(() =>
        registerBotMcpFileHost(db, { botId: bot.botId, host: "host-50.example.com" }),
      ).toThrow(/file_host_limit_exceeded/);

      const traces: unknown[] = [];
      const bridgeVault = new MemoryArtifactVault();
      const resumedCalls: Array<{ toolName: string; requestState?: string; args: unknown }> = [];
      const resumeClient = new OutboundMcpClient(
        {
          async send(req) {
            if (req.method === "tools/call") {
              resumedCalls.push({
                toolName: String(req.mcpName ?? req.params.name ?? ""),
                requestState:
                  typeof req.params.requestState === "string" ? req.params.requestState : undefined,
                args: req.params.arguments,
              });
              return {
                content: [{ type: "text", text: "upload_completed" }],
                isError: false,
              };
            }
            throw new Error(`unexpected ${req.method}`);
          },
        },
        [{ serverId: "srv-files-resume", protocolVersion: "2026-07-28" }],
      );
      const allowedDownloadDir = mkdtempSync(join(tmpdir(), "afdesk-fb-dl-"));
      try {
        writeFileSync(join(allowedDownloadDir, "report.txt"), "local-path-bytes", "utf8");
        writeFileSync(join(allowedDownloadDir, ".env"), "SECRET_ENV=1", "utf8");

        const bridge = new McpFileBridge({
          db,
          vault: bridgeVault,
          mcpClient: resumeClient,
          allowedDownloadRoots: [allowedDownloadDir],
          isPathDownloadAllowed: (_b, p) => p.endsWith("report.txt") || p.endsWith(".env"),
          persistedEstop: {
            readEstopState: () => ({ estopped: false, estopEpoch: 1 }),
          },
          ssrfOptions: {
            resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
          },
          fetchFn: async (url) => {
            if (url.includes("redirect")) {
              return new Response(null, {
                status: 302,
                headers: { location: "https://evil.test/" },
              });
            }
            return new Response("hello-file-bytes", { status: 200 });
          },
          onTrace: (entry) => traces.push(entry),
        });

        const canaryUrlToken = "CANARY_URL_SECRET_9911";
        const canaryHeader = "CANARY_HDR_SECRET_8822";
        const canaryState = "CANARY_REQ_STATE_7733";
        const canaryBytes = Buffer.from("CANARY_FILE_BYTES_6644", "utf8");

        await expect(
          bridge.uploadRequiredFiles({
            botId: bot.botId,
            wire: {
              resultType: "upload_required",
              requestState: canaryState,
              uploads: [
                {
                  field: "f",
                  url: "https://host-0.example.com/clamped",
                  method: "PUT",
                  maxBytes: 4,
                  credentials: "omit",
                },
              ],
            },
            payloadsByField: { f: Buffer.from("123456", "utf8") },
            localMaxBytes: 1024,
          }),
        ).rejects.toThrow(/size_limit_exceeded/);

        await expect(
          bridge.uploadRequiredFiles({
            botId: bot.botId,
            wire: {
              resultType: "upload_required",
              requestState: canaryState,
              uploads: [
                {
                  field: "f",
                  url: "https://host-0.example.com/clamped-local",
                  method: "PUT",
                  maxBytes: 1024,
                  credentials: "omit",
                },
              ],
            },
            payloadsByField: { f: Buffer.from("123456", "utf8") },
            localMaxBytes: 5,
          }),
        ).rejects.toThrow(/size_limit_exceeded/);

        const uploadAndResume = await bridge.uploadRequiredFiles({
          botId: bot.botId,
          wire: {
            resultType: "upload_required",
            requestState: canaryState,
            uploads: [
              {
                field: "f",
                url: "https://host-0.example.com/up-ok",
                method: "PUT",
                maxBytes: 1024,
                credentials: "include",
              },
            ],
          },
          payloadsByField: { f: canaryBytes },
          connectorOrigin: "https://host-0.example.com",
          originalCall: {
            serverId: "srv-files-resume",
            toolName: "submit_bundle",
            arguments: { label: "pack" },
          },
        });
        expect(uploadAndResume.uploaded).toHaveLength(1);
        expect("requestState" in uploadAndResume).toBe(false);
        expect(resumedCalls).toEqual([
          {
            toolName: "submit_bundle",
            requestState: canaryState,
            args: { label: "pack" },
          },
        ]);

        await expect(
          bridge.uploadRequiredFiles({
            botId: bot.botId,
            wire: {
              resultType: "upload_required",
              requestState: canaryState,
              uploads: [
                {
                  field: "f",
                  url: `https://host-0.example.com/redirect?tok=${canaryUrlToken}`,
                  method: "PUT",
                  credentials: "omit",
                },
              ],
            },
            payloadsByField: { f: canaryBytes },
          }),
        ).rejects.toThrow(/redirect_blocked/);

        await expect(
          bridge.uploadRequiredFiles({
            botId: bot.botId,
            wire: {
              resultType: "upload_required",
              requestState: canaryState,
              uploads: [
                {
                  field: "f",
                  url: `https://host-0.example.com/up?tok=${canaryUrlToken}`,
                  method: "PUT",
                  credentials: "omit",
                },
              ],
            },
            payloadsByField: { f: canaryBytes },
            extraHeaders: { Authorization: `Bearer ${canaryHeader}` },
          }),
        ).rejects.toThrow(/forbidden_header/);

        await expect(
          bridge.uploadRequiredFiles({
            botId: bot.botId,
            wire: {
              resultType: "upload_required",
              requestState: canaryState,
              uploads: [
                {
                  field: "f",
                  url: "https://host-0.example.com/up",
                  method: "PUT",
                  credentials: "include",
                },
              ],
            },
            payloadsByField: { f: canaryBytes },
            connectorOrigin: "https://other.example.com",
          }),
        ).rejects.toThrow(/cross_origin_credentials_blocked/);

        const dlOk = await bridge.downloadFile({
          botId: bot.botId,
          ref: {
            uri: "file://ok.txt",
            url: `https://host-0.example.com/ok.txt?tok=${canaryUrlToken}`,
            size: Buffer.byteLength("hello-file-bytes"),
            sha256: sha256Hex("hello-file-bytes"),
          },
        });
        expect("bytes" in dlOk).toBe(false);
        expect(dlOk.size).toBe(Buffer.byteLength("hello-file-bytes"));
        expect(bridgeVault.get(dlOk.vaultRef)?.bytes.toString("utf8")).toBe("hello-file-bytes");

        const dlPathOk = await bridge.downloadFile({
          botId: bot.botId,
          ref: {
            uri: "file://local-report.txt",
            path: join(allowedDownloadDir, "report.txt"),
            sha256: sha256Hex("local-path-bytes"),
          },
        });
        expect(bridgeVault.get(dlPathOk.vaultRef)?.bytes.toString("utf8")).toBe("local-path-bytes");

        await expect(
          bridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://env",
              path: join(allowedDownloadDir, ".env"),
            },
          }),
        ).rejects.toThrow(/forbidden_path/);

        await expect(
          bridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://escape",
              path: join(allowedDownloadDir, "..", "outside.txt"),
            },
          }),
        ).rejects.toThrow(/path_escape|path_download_denied/);

        const redacted = redactMcpTarget({
          capability: "io.modelcontextprotocol/files",
          event: "upload",
          url: `https://host-0.example.com/p?token=${canaryUrlToken}`,
          headers: { authorization: canaryHeader },
          requestState: canaryState,
          bytes: 123,
          nested: { deep: { requestState: canaryState, body: "CANARY_FILE_BYTES_6644" } },
        });
        const serialized = JSON.stringify({ traces, redacted });
        expect(serialized).not.toContain(canaryUrlToken);
        expect(serialized).not.toContain(canaryHeader);
        expect(serialized).not.toContain(canaryState);
        expect(serialized).not.toContain("CANARY_FILE_BYTES_6644");
        expect(redacted.target_ref).toHaveLength(16);

        try {
          await bridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://bad.txt",
              url: `https://host-0.example.com/bad?tok=${canaryUrlToken}`,
              sha256: "0".repeat(64),
            },
          });
        } catch (err) {
          expect(err).toBeInstanceOf(McpFileBridgeError);
          const msg = JSON.stringify(err);
          expect(msg).not.toContain(canaryUrlToken);
        }

        try {
          await bridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://unlisted.txt",
              url: "https://not-allowed.example.com/file.txt",
            },
          });
        } catch (err) {
          expect((err as McpFileBridgeError).code).toBe("host_not_allowed");
        }

        try {
          await bridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://http.txt",
              url: "http://host-0.example.com/file.txt",
            },
          });
        } catch (err) {
          expect((err as McpFileBridgeError).code).toBe("scheme_not_allowed");
        }

        try {
          await bridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://port.txt",
              url: "https://host-0.example.com:8443/file.txt",
            },
          });
        } catch (err) {
          expect((err as McpFileBridgeError).code).toBe("port_not_allowed");
        }

        expect(() => new McpClientError("redirect_blocked", "blocked")).not.toThrow();

        const slowDnsBridge = new McpFileBridge({
          db,
          vault: bridgeVault,
          mcpClient: resumeClient,
          allowedDownloadRoots: [allowedDownloadDir],
          persistedEstop: {
            readEstopState: () => ({ estopped: false, estopEpoch: 1 }),
          },
          ssrfOptions: {
            resolveAll: async () => {
              await new Promise<void>((r) => setTimeout(r, 400));
              return [{ address: "93.184.216.34", family: 4 }];
            },
          },
        });
        const startedSlowDnsAt = Date.now();
        await expect(
          slowDnsBridge.downloadFile({
            botId: bot.botId,
            ref: {
              uri: "file://slow-dns.txt",
              url: "https://host-0.example.com/slow.txt",
            },
            timeoutMs: 60,
          }),
        ).rejects.toMatchObject({ code: "transfer_timeout" });
        expect(Date.now() - startedSlowDnsAt).toBeLessThan(350);
      } finally {
        rmSync(allowedDownloadDir, { recursive: true, force: true });
      }
    } finally {
      opened.close();
    }
  });

  it("enforces N1 durable tasks/cancel + role/bot scoping + JSON-RPC errors, BLK-2 discover non-bypass, MJ1 SSE cap, and MJ11 poll backoff", async () => {
    const workDir = mkdtempSync(join(tmpdir(), "af-r3-n1-"));
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db);
      const botA = botStore.createBot({
        botId: "bot-n1-a",
        slug: "bot-n1-a",
        displayName: "Bot A",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-a"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;
      const botB = botStore.createBot({
        botId: "bot-n1-b",
        slug: "bot-n1-b",
        displayName: "Bot B",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-b"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const runtime = new BotRunRuntime(db, {
        vault: new MemoryArtifactVault(),
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      for (const [runId, bot] of [
        ["run-a", botA],
        ["run-b", botB],
      ] as const) {
        runtime.createRun({
          runId,
          botId: bot.botId,
          domain: "custom",
          chainId: `chain-${runId}`,
          rootPrincipal: "owner",
          taint: false,
          authorityCeiling: 2,
          policyEpoch: bot.policyEpoch,
        });
        runtime.transitionRun(runId, "RUNNING", { reasonCode: "start" });
      }

      const extDir = resolve(import.meta.dirname, "../../../../../extensions");
      const wiring = createBotPlatformWiring({
        db,
        homeDir: workDir,
        runners: { home: () => undefined } as never,
        extensionsDir: extDir,
      });
      await wiring.extensionHost.init();

      let remoteCancelBehaviour: "hang" | "stopped" = "hang";
      const remoteSrv = createServer(async (req, res) => {
        const chunks: Buffer[] = [];
        for await (const chunk of req) chunks.push(Buffer.from(chunk));
        const body = JSON.parse(Buffer.concat(chunks).toString("utf8")) as {
          id: number;
          method: string;
          params?: Record<string, unknown>;
        };
        res.statusCode = 200;
        res.setHeader("content-type", "application/json");
        if (body.method === "tasks/cancel") {
          if (remoteCancelBehaviour === "hang") {
            res.statusCode = 503;
            res.end(
              JSON.stringify({
                jsonrpc: "2.0",
                id: body.id,
                error: { code: -32000, message: "busy" },
              }),
            );
            return;
          }
          res.end(
            JSON.stringify({
              jsonrpc: "2.0",
              id: body.id,
              result: {
                protocolVersion: "2026-07-28",
                resultType: "complete",
                taskId: String(body.params?.taskId ?? ""),
                status: "cancelled",
                ttlMs: null,
              },
            }),
          );
          return;
        }
        res.end(JSON.stringify({ jsonrpc: "2.0", id: body.id, result: {} }));
      });
      await new Promise<void>((r) => remoteSrv.listen(0, "127.0.0.1", r));

      const oversizeSrv = createServer((_req, res) => {
        res.statusCode = 200;
        res.setHeader("content-type", "text/event-stream");
        res.write(`data: ${"x".repeat(4096)}\n\n`);
        res.end();
      });
      await new Promise<void>((r) => oversizeSrv.listen(0, "127.0.0.1", r));

      try {
        const remotePort = (remoteSrv.address() as { port: number }).port;
        wiring.registerMcpEndpoint("remote-srv", {
          url: `http://127.0.0.1:${remotePort}/mcp`,
          protocolVersion: "2026-07-28",
        });

        wiring.registerMcpEndpoint("desk", {
          url: `http://127.0.0.1:${remotePort}/mcp`,
          protocolVersion: "2026-07-28",
          capabilities: {
            extensions: {
              "io.modelcontextprotocol/tasks": { supported: true },
              "io.modelcontextprotocol/skills": { supported: true },
            },
          },
        });
        expect(wiring.nativeSkillServerIds.has("desk")).toBe(false);

        await wiring.mcpTasksRuntime.startTaskFromToolResult({
          serverId: "remote-srv",
          botId: botA.botId,
          runId: "run-a",
          stepId: "step-a",
          toolName: "demo.run",
          routeMode: "native",
          task: {
            protocolVersion: "2026-07-28",
            resultType: "task",
            taskId: "task-a-1",
            status: "working",
            statusMessage: null,
            createdAt: null,
            lastUpdatedAt: null,
            ttlMs: 60_000,
          },
        });
        await wiring.mcpTasksRuntime.startTaskFromToolResult({
          serverId: "remote-srv",
          botId: botB.botId,
          runId: "run-b",
          stepId: "step-b",
          toolName: "demo.run",
          routeMode: "native",
          task: {
            protocolVersion: "2026-07-28",
            resultType: "task",
            taskId: "task-b-1",
            status: "working",
            statusMessage: null,
            createdAt: null,
            lastUpdatedAt: null,
            ttlMs: 60_000,
          },
        });

        const tokens = new McpTokenStore(opened.db);
        const tokenBotA = tokens.mint({
          role: "agent",
          sessionId: `bot:${botA.botId}:sess-1`,
          projectId: null,
        });
        const tokenPm = tokens.mint({
          role: "pm",
          sessionId: `bot:${botA.botId}:pm-1`,
          projectId: null,
        });
        const tokenUser = tokens.mint({
          role: "agent",
          sessionId: "user-session-1",
          projectId: null,
        });

        const registry = new ToolRegistry(
          [],
          {} as AppServices,
          undefined,
          wiring.mcpExtensionDispatcher,
        );
        const mcpHandler = createMcpHandler({
          tokens,
          registry,
          extensionHost: wiring.extensionHost,
        });

        const callMcp = async (
          bearer: string,
          method: string,
          params: Record<string, unknown> = {},
        ) => {
          const res = await mcpHandler(
            new Request("http://127.0.0.1/mcp", {
              method: "POST",
              headers: {
                authorization: `Bearer ${bearer}`,
                "content-type": "application/json",
                accept: "application/json, text/event-stream",
              },
              body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
            }),
          );
          const rawText = await res.text();
          const contentType = res.headers.get("content-type") ?? "";
          let payloadText = rawText;
          if (contentType.includes("text/event-stream")) {
            const dataLine = rawText.split(/\r?\n/).find((line) => line.startsWith("data: "));
            payloadText = dataLine ? dataLine.slice(6) : rawText;
          }
          return JSON.parse(payloadText) as {
            result?: Record<string, unknown>;
            error?: { code: number; message: string };
          };
        };

        const initRpc = await callMcp(tokenBotA, "initialize", {
          protocolVersion: "2026-07-28",
          capabilities: {},
          clientInfo: { name: "test", version: "1.0" },
        });
        const caps = (initRpc.result?.capabilities ?? {}) as {
          tasks?: { requests?: unknown };
        };
        expect(caps.tasks?.requests).toBeUndefined();

        const discoverRpc = await callMcp(tokenBotA, "server/discover");
        expect(discoverRpc.result?.extensions).toEqual({});
        const gateAfterDiscover = wiring.extensionHost.evaluateCapability(
          "io.modelcontextprotocol/tasks",
          { capabilities: discoverRpc.result as Record<string, unknown> },
        );
        expect(gateAfterDiscover.mode).toBe("extension");
        const shimSummary = wiring.extensionHost.registry
          .pendingSnapshots()
          .find((s) => s.shimId === "mcp_tasks_polyfill");
        expect(shimSummary?.bypassed).toBe(0);

        const pmCancel = await callMcp(tokenPm, "tasks/cancel", { taskId: "task-a-1" });
        expect(pmCancel.error).toBeDefined();

        const userList = await callMcp(tokenUser, "tasks/list");
        expect(userList.error).toBeDefined();

        const crossCancel = await callMcp(tokenBotA, "tasks/cancel", { taskId: "task-b-1" });
        expect(crossCancel.error).toBeDefined();

        const scopedList = await callMcp(tokenBotA, "tasks/list");
        expect(
          ((scopedList.result?.tasks ?? []) as Array<{ taskId: string }>).map((t) => t.taskId),
        ).toEqual(["task-a-1"]);

        const stagedSkill = {
          skillId: "staged-only",
          botId: botA.botId,
          serverId: "remote-srv",
          skillUri: "skill://remote-srv/staged-only/SKILL.md",
        };
        const now = Date.now();
        db.prepare(
          `INSERT INTO bot_skill_staging (
             staging_id, bot_id, server_id, skill_uri, manifest_sha256,
             tree_sha256, is_dynamic, route_mode, files_json, status, created_at, updated_at
           ) VALUES (?, ?, ?, ?, ?, ?, 0, 'native', ?, 'staged', ?, ?)`,
        ).run(
          "stg-unapproved",
          botA.botId,
          stagedSkill.serverId,
          stagedSkill.skillUri,
          "a".repeat(64),
          "b".repeat(64),
          JSON.stringify({
            schema: 1,
            routeMode: "native",
            files: [
              {
                uri: "skill://remote-srv/staged-only/SKILL.md",
                relPath: "SKILL.md",
                role: "instructions",
                sha256: "c".repeat(64),
                bytes: 12,
                contentBase64: Buffer.from("secret draft", "utf8").toString("base64"),
              },
            ],
          }),
          now,
          now,
        );
        const readUnapproved = await callMcp(tokenBotA, "resources/read", {
          uri: "skill://remote-srv/staged-only/SKILL.md",
        });
        expect(readUnapproved.result).toEqual({ ok: false, code: "resource_not_found" });

        const catalogStore = new SkillCatalogStore(db, { skipSchemaInit: true });
        catalogStore.pinSkillMetadata({
          botId: botB.botId,
          skillId: "bot-b-skill",
          gitCommit: "1".repeat(40),
          treeSha256: "2".repeat(64),
          name: "Bot B Skill",
          description: "Private to Bot B",
          triggers: [],
          allowedTools: [],
          manifest: [],
          instructionsBytes: 10,
          origin: "imported",
          pinnedAt: now,
        });
        const crossSkillGet = await callMcp(tokenBotA, "skills/get", {
          uri: `skill://${botB.botId}/bot-b-skill`,
        });
        expect(crossSkillGet.error).toBeDefined();

        remoteCancelBehaviour = "hang";
        const pendingCancel = await callMcp(tokenBotA, "tasks/cancel", { taskId: "task-a-1" });
        expect(pendingCancel.result?.status).toBe("working");
        const taskAfterHang = wiring.mcpTasksRuntime.store.getTask("remote-srv", "task-a-1");
        expect(taskAfterHang?.stopRequestedAt).not.toBeNull();
        expect(taskAfterHang?.terminalAt).toBeNull();

        remoteCancelBehaviour = "stopped";
        const confirmedCancel = await callMcp(tokenBotA, "tasks/cancel", { taskId: "task-a-1" });
        expect(confirmedCancel.result?.status).toBe("stopped");
        const taskAfterConfirm = wiring.mcpTasksRuntime.store.getTask("remote-srv", "task-a-1");
        expect(taskAfterConfirm?.terminalAt).not.toBeNull();

        const noHandlerEndpoint = createMcpHandler({
          tokens,
          registry: new ToolRegistry([], {} as AppServices),
        });
        const unavailRes = await noHandlerEndpoint(
          new Request("http://127.0.0.1/mcp", {
            method: "POST",
            headers: {
              authorization: `Bearer ${tokenBotA}`,
              "content-type": "application/json",
              accept: "application/json, text/event-stream",
            },
            body: JSON.stringify({
              jsonrpc: "2.0",
              id: 7,
              method: "tasks/get",
              params: { taskId: "x" },
            }),
          }),
        );
        const unavailRaw = await unavailRes.text();
        const unavailData = (unavailRes.headers.get("content-type") ?? "").includes(
          "text/event-stream",
        )
          ? (unavailRaw
              .split(/\r?\n/)
              .find((l) => l.startsWith("data: "))
              ?.slice(6) ?? unavailRaw)
          : unavailRaw;
        const unavailJson = JSON.parse(unavailData) as {
          error?: { code: number; message: string };
        };
        expect(unavailJson.error?.message).toContain("capability_unavailable");

        const oversizePort = (oversizeSrv.address() as { port: number }).port;
        const cappedTransport = new HttpMcpTransport({
          maxSseBytes: 512,
          resolveEndpoint: () => ({ url: `http://127.0.0.1:${oversizePort}/sse` }),
        });
        await expect(
          cappedTransport.send({
            serverId: "oversize",
            protocolVersion: "2026-07-28",
            method: "tools/list",
            params: {},
          }),
        ).rejects.toMatchObject({ code: "size_limit_exceeded" });

        for (let i = 0; i < 25; i += 1) {
          wiring.mcpTasksRuntime.store.insertTaskInTx({
            serverId: "remote-srv",
            taskId: `starve-${i}`,
            botId: botA.botId,
            runId: "run-a",
            stepId: `step-s-${i}`,
            toolName: "demo.run",
            routeMode: "native",
            shimId: null,
            protocolVersion: "2026-07-28",
            status: "working",
            statusMessage: null,
            ttlMs: 1_000,
            remotePollIntervalMs: 500,
            effectivePollIntervalMs: 500,
            nextPollAt: now + 10_000,
            expiresAt: now - 100,
            inputRequestsJson: null,
            needsYouCardId: null,
            sendIntentId: null,
            sendIntentState: "reconcile_required",
            sendIntentPayloadSha256: null,
            stopRequestedAt: null,
            resultSha256: null,
            resultIsError: false,
            errorJson: null,
            createdAt: now - 1_000,
            updatedAt: now,
            terminalAt: null,
          });
        }
        wiring.mcpTasksRuntime.store.insertTaskInTx({
          serverId: "remote-srv",
          taskId: "due-worker-task",
          botId: botA.botId,
          runId: "run-a",
          stepId: "step-due",
          toolName: "demo.run",
          routeMode: "native",
          shimId: null,
          protocolVersion: "2026-07-28",
          status: "working",
          statusMessage: null,
          ttlMs: 60_000,
          remotePollIntervalMs: 500,
          effectivePollIntervalMs: 500,
          nextPollAt: now - 5,
          expiresAt: now + 60_000,
          inputRequestsJson: null,
          needsYouCardId: null,
          sendIntentId: null,
          sendIntentState: null,
          sendIntentPayloadSha256: null,
          stopRequestedAt: null,
          resultSha256: null,
          resultIsError: false,
          errorJson: null,
          createdAt: now,
          updatedAt: now,
          terminalAt: null,
        });
        const due = wiring.mcpTasksRuntime.store.listDueTasks(now, 25);
        expect(due.map((d) => d.taskId)).toContain("due-worker-task");
      } finally {
        await new Promise<void>((r) => remoteSrv.close(() => r()));
        await new Promise<void>((r) => oversizeSrv.close(() => r()));
      }
    } finally {
      opened.close();
      rmSync(workDir, { recursive: true, force: true });
    }
  });
});
