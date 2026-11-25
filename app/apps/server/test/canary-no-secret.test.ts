import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import WebSocket from "ws";
import { z } from "zod";
import { BotStore } from "../src/bots/core/bot-store";
import { HttpMcpTransport, OutboundMcpClient } from "../src/bots/mcp-client";
import { McpTasksRuntime } from "../src/bots/mcp-tasks";
import { MemoryArtifactVault } from "../src/bots/receipts/receipt-validators";
import { McpFileBridge, registerBotMcpFileHost } from "../src/bots/runtime/file-bridge";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import { openDatabase } from "../src/db/client";
import {
  ExtensionHost,
  redactMcpError,
  redactMcpTarget,
  withMcpRedactionDisabledForTest,
} from "../src/extensions";
import { defineTool, ToolError, ToolOutput } from "../src/mcp/define";
import { createMcpHandler } from "../src/mcp/endpoint";
import { ToolRegistry } from "../src/mcp/registry";
import { McpTokenStore } from "../src/mcp/tokens";
import { startServer } from "../src/server";
import type { AppServices } from "../src/services/container";
import { ServiceError } from "../src/services/errors";

const REPO_EXTENSIONS_DIR = resolve(
  fileURLToPath(new URL("../../../../extensions", import.meta.url)),
);

const CANARIES = Object.freeze({
  signedUrl: "https://uploads.example.com/presigned?X-Amz-Signature=CANARY_URL_TOKEN_9f8a7b6c",
  headerSecret: "CANARY_HEADER_SECRET_4c3d2e1f",
  requestState: "CANARY_REQUEST_STATE_7a6b5c4d",
  fileBytes: "CANARY_FILE_BYTES_PAYLOAD_1d2e3f4a",
  dotEnvSecret: "CANARY_DOTENV_API_KEY_8e9f0a1b",
  authJsonSecret: "CANARY_AUTH_JSON_REFRESH_3b4c5d6e",
});

function countCanaryLeaks(corpus: string): string[] {
  const found: string[] = [];
  for (const [name, token] of Object.entries(CANARIES)) {
    if (corpus.includes(token)) found.push(name);
  }
  return found;
}

describe("O4: Canary zero-secret logging across URL, headers, requestState, file bytes, .env, and auth.json", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  async function runCanaryPipeline(): Promise<{
    logsText: string;
    registryLogsText: string;
    toolResultsText: string;
    clientErrorsText: string;
    dbDump: string;
    ipcText: string;
  }> {
    const workDir = mkdtempSync(join(tmpdir(), "afdesk-canary-o4-"));
    tempDirs.push(workDir);
    const serverDataDir = join(workDir, "server-home");
    const dbConn = openDatabase(join(workDir, "agentflow.db"));
    const logs: string[] = [];
    const registryLogs: string[] = [];
    const toolResults: unknown[] = [];
    const clientErrors: string[] = [];
    const realIpcFrames: string[] = [];
    const vault = new MemoryArtifactVault();
    const canaryBlob = `${CANARIES.signedUrl} ${CANARIES.headerSecret} ${CANARIES.requestState} ${CANARIES.fileBytes} ${CANARIES.dotEnvSecret} ${CANARIES.authJsonSecret}`;

    const nativeFilesClient = new OutboundMcpClient(
      {
        async send(req) {
          if (req.method === "tools/call") {
            return {
              resultType: "upload_required",
              requestState: CANARIES.requestState,
              uploads: [
                {
                  field: "f",
                  url: CANARIES.signedUrl,
                  method: "PUT",
                  credentials: "omit",
                },
              ],
              _meta: {
                "io.modelcontextprotocol/files": {
                  downloads: [
                    {
                      uri: "file://canary.bin",
                      url: CANARIES.signedUrl,
                    },
                  ],
                },
                headers: { authorization: CANARIES.headerSecret },
                form: { token: CANARIES.dotEnvSecret },
              },
            };
          }
          throw new Error(`unexpected ${req.method}`);
        },
      },
      [{ serverId: "srv-native-files", protocolVersion: "2026-07-28" }],
    );

    const host = new ExtensionHost({
      extensionsDir: REPO_EXTENSIONS_DIR,
      mcpClient: nativeFilesClient,
      onLog: (record) => {
        logs.push(JSON.stringify(record));
      },
      ports: {
        fileBridge: {
          handleUpload: async () => ({
            code: "upstream_error",
            bytes: CANARIES.fileBytes.length,
            statusClass: "5xx",
          }),
          handleDownload: async () => ({
            code: "ok",
            bytes: 64,
            statusClass: "2xx",
          }),
        },
      },
    });
    await host.init();

    const nativeFilesRes = await host.invokeExtension(
      "io.modelcontextprotocol/files",
      { capabilities: { files: {} } },
      {
        operation: "tools/call",
        serverId: "srv-native-files",
        toolName: "upload_tool",
        arguments: {},
      },
    );
    toolResults.push(nativeFilesRes);

    const directRedacted = redactMcpTarget({
      capability: "io.modelcontextprotocol/files",
      event: "file_transfer",
      url: CANARIES.signedUrl,
      headers: { authorization: `Bearer ${CANARIES.headerSecret}` },
      form: { token: CANARIES.dotEnvSecret },
      requestState: CANARIES.requestState,
      bytes: CANARIES.fileBytes.length,
      fileBytes: CANARIES.fileBytes,
      authJson: CANARIES.authJsonSecret,
      status_class: 403,
      code: "redirect_blocked",
    });
    logs.push(JSON.stringify(directRedacted));

    const errorRedacted = redactMcpError(
      new Error(
        `upstream failed url=${CANARIES.signedUrl} header=${CANARIES.headerSecret} state=${CANARIES.requestState} bytes=${CANARIES.fileBytes} env=${CANARIES.dotEnvSecret} auth=${CANARIES.authJsonSecret}`,
      ),
      {
        event: "from_a_link_fetch",
        capability: "io.modelcontextprotocol/files",
        url: CANARIES.signedUrl,
        status: 502,
        fallbackCode: "upstream_error",
      },
    );
    logs.push(JSON.stringify(errorRedacted));

    await host.invokeExtension(
      "io.modelcontextprotocol/files",
      { capabilities: {} },
      {
        operation: "files/upload",
        botId: "bot-canary",
        runId: "run-canary",
        uploadRequired: {
          resultType: "upload_required",
          requestState: CANARIES.requestState,
          uploads: [{ field: "f", url: CANARIES.signedUrl, method: "PUT" }],
        },
        payload: {
          headers: { "x-secret": CANARIES.headerSecret },
          bytes: CANARIES.fileBytes,
          env: CANARIES.dotEnvSecret,
          authJson: CANARIES.authJsonSecret,
        },
      },
    );

    const tokens = new McpTokenStore(dbConn.db);
    const bearer = tokens.mint({ role: "agent", sessionId: "s-canary", projectId: "p-canary" });

    const registry = new ToolRegistry(
      [
        defineTool({
          name: "canary_fail",
          description: "Throws an error with secrets",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new Error(`leaked ${canaryBlob}`);
          },
        }),
        defineTool({
          name: "canary_tool_error",
          description: "Throws a ToolError with secrets",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new ToolError(`tool failed ${canaryBlob}`);
          },
        }),
        defineTool({
          name: "canary_service_error",
          description: "Throws a ServiceError with secrets",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new ServiceError(502, "upstream_error", `service failed ${canaryBlob}`);
          },
        }),
        defineTool({
          name: "canary_state",
          description: "Returns nested plain object with sensitive fields",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => ({
            ok: true,
            requestState: CANARIES.requestState,
            url: CANARIES.signedUrl,
            signedUrl: CANARIES.signedUrl,
            headers: { authorization: CANARIES.headerSecret },
            form: { token: CANARIES.dotEnvSecret },
            nested: {
              deep: {
                requestState: CANARIES.requestState,
                url: CANARIES.signedUrl,
                signedUrl: CANARIES.signedUrl,
                headers: { cookie: CANARIES.authJsonSecret },
                form: { key: CANARIES.dotEnvSecret },
              },
            },
          }),
        }),
        defineTool({
          name: "canary_tool_output",
          description: "Returns ToolOutput with sensitive _meta and structuredContent",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () =>
            new ToolOutput("sanitized_summary", [], {
              _meta: {
                url: CANARIES.signedUrl,
                nested: {
                  requestState: CANARIES.requestState,
                  headers: { x: CANARIES.headerSecret },
                },
              },
              structuredContent: {
                signedUrl: CANARIES.signedUrl,
                form: { secret: CANARIES.dotEnvSecret },
              },
            }),
        }),
        defineTool({
          name: "canary_describe_fail",
          description: "Fails during input description",
          roles: ["agent"],
          scope: "global",
          input: z.object({ mode: z.string().optional() }).strict(),
          describeInput: async () => {
            throw new Error(`describe ${canaryBlob}`);
          },
          handler: async () => "ok",
        }),
      ],
      {} as AppServices,
      (msg) => {
        registryLogs.push(msg);
        logs.push(msg);
      },
    );

    const listed = await registry.listNow("agent", {
      sessionId: "s-canary",
      projectId: "p-canary",
    });
    toolResults.push(listed);

    const caller = {
      caller: "mcp" as const,
      role: "agent" as const,
      sessionId: "s-canary",
      projectId: "p-canary",
      signal: new AbortController().signal,
    };
    const stateCallResult = await registry.call("canary_state", {}, caller);
    toolResults.push(stateCallResult);
    const toolOutputResult = await registry.call("canary_tool_output", {}, caller);
    toolResults.push(toolOutputResult);
    const failCallResult = await registry.call("canary_fail", {}, caller);
    toolResults.push(failCallResult);
    const toolErrorResult = await registry.call("canary_tool_error", {}, caller);
    toolResults.push(toolErrorResult);
    const serviceErrorResult = await registry.call("canary_service_error", {}, caller);
    toolResults.push(serviceErrorResult);

    const handler = createMcpHandler({
      tokens,
      registry,
      log: (msg) => {
        logs.push(msg);
      },
    });

    for (const [reqId, toolName] of [
      [99, "canary_fail"],
      [100, "canary_tool_error"],
      [101, "canary_service_error"],
      [102, "canary_state"],
    ] as const) {
      const resp = await handler(
        new Request("http://127.0.0.1/mcp", {
          method: "POST",
          headers: {
            authorization: `Bearer ${bearer}`,
            "content-type": "application/json",
            accept: "application/json, text/event-stream",
          },
          body: JSON.stringify({
            jsonrpc: "2.0",
            id: reqId,
            method: "tools/call",
            params: { name: toolName, arguments: {} },
          }),
        }),
      );
      realIpcFrames.push(await resp.text());
    }

    const serverToken = "canary-real-server-token";
    const srv = await startServer({
      port: 0,
      dataDir: serverDataDir,
      token: serverToken,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      extensionsDir: REPO_EXTENSIONS_DIR,
    });
    try {
      const ws = new WebSocket(`${srv.url.replace("http", "ws")}/ws`, {
        headers: { authorization: `Bearer ${serverToken}` },
      });
      await new Promise<void>((resolveWs, rejectWs) => {
        ws.on("open", () => {
          ws.send(JSON.stringify({ type: "subscribe", fromSeq: 0 }));
        });
        ws.on("error", rejectWs);
        ws.on("message", (data) => {
          const text = data.toString();
          realIpcFrames.push(text);
          const parsed = JSON.parse(text) as { type?: string };
          if (parsed.type === "hello") {
            resolveWs();
          }
        });
      });

      const srvStatusRes = await fetch(`${srv.url}/api/bots/status`, {
        headers: { authorization: `Bearer ${serverToken}` },
      });
      realIpcFrames.push(await srvStatusRes.text());

      const srvAgentBearer = srv.services.mcpTokens.mint({
        role: "agent",
        sessionId: "s-srv-canary",
        projectId: "p-srv-canary",
      });
      const srvMcpRes = await fetch(`${srv.url}/mcp`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${srvAgentBearer}`,
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 201,
          method: "tools/call",
          params: { name: "unknown_canary_tool", arguments: {} },
        }),
      });
      realIpcFrames.push(await srvMcpRes.text());

      srv.store.append([
        {
          type: "agent.status",
          sessionId: "s-srv-canary",
          payload: {
            state: "idle",
            detail: redactMcpTarget({
              capability: "io.modelcontextprotocol/files",
              event: "ws_canary",
              url: CANARIES.signedUrl,
              headers: { authorization: CANARIES.headerSecret },
              requestState: CANARIES.requestState,
              code: "ok",
            }),
          },
        } as never,
      ]);
      await new Promise<void>((resolveWait) => setTimeout(resolveWait, 40));
      ws.close();
    } finally {
      await srv.close({ stopRunner: false });
    }

    const rpcErrTransport = new HttpMcpTransport({
      resolveEndpoint: () => ({ url: "https://mcp.example.com/rpc" }),
      fetchFn: async () =>
        new Response(
          JSON.stringify({
            jsonrpc: "2.0",
            id: 1,
            error: { code: -32000, message: canaryBlob },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        ),
    });
    const outClient = new OutboundMcpClient(rpcErrTransport, [
      { serverId: "srv-err", protocolVersion: "2026-07-28" },
    ]);
    try {
      await outClient.callTool({ serverId: "srv-err", toolName: "canary_fail", arguments: {} });
    } catch (err) {
      clientErrors.push(JSON.stringify(err));
      if (err instanceof Error) clientErrors.push(err.message);
    }

    const httpErrTransport = new HttpMcpTransport({
      resolveEndpoint: () => ({ url: CANARIES.signedUrl }),
      fetchFn: async () => new Response(canaryBlob, { status: 502 }),
    });
    try {
      await httpErrTransport.send({
        serverId: "srv-http",
        protocolVersion: "2026-07-28",
        method: "tools/list",
        params: {},
      });
    } catch (err) {
      clientErrors.push(JSON.stringify(err));
      if (err instanceof Error) clientErrors.push(err.message);
    }

    const netErrTransport = new HttpMcpTransport({
      resolveEndpoint: () => ({ url: CANARIES.signedUrl }),
      fetchFn: async () => {
        throw new Error(`socket failed ${canaryBlob}`);
      },
    });
    try {
      await netErrTransport.send({
        serverId: "srv-net",
        protocolVersion: "2026-07-28",
        method: "tools/list",
        params: {},
      });
    } catch (err) {
      clientErrors.push(JSON.stringify(err));
      if (err instanceof Error) clientErrors.push(err.message);
    }

    const botStore = new BotStore(dbConn.client);
    const bot = botStore.createBot({
      botId: "bot-canary",
      slug: "canary-bot",
      displayName: "Canary Bot",
      kind: "specialist",
      role: "ops",
      soulSha256: "a".repeat(64),
      autonomyLevel: 2,
      execTier: 1,
    }).bot;
    const botRt = new BotRunRuntime(dbConn.client, {
      vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    botRt.createRun({
      runId: "run-canary-1",
      botId: bot.botId,
      domain: "custom",
      chainId: "chain-canary",
      rootPrincipal: "owner",
      taint: false,
      authorityCeiling: 2,
      policyEpoch: bot.policyEpoch,
    });
    botRt.transitionRun("run-canary-1", "RUNNING", { reasonCode: "start" });

    registerBotMcpFileHost(dbConn.client, {
      botId: bot.botId,
      host: "uploads.example.com",
    });
    const bridge = new McpFileBridge({
      db: dbConn.client,
      vault,
      persistedEstop: { readEstopState: () => ({ estopped: false, estopEpoch: 1 }) },
      ssrfOptions: { resolveAll: async () => [{ address: "93.184.216.34", family: 4 }] },
      fetchFn: async () => new Response(CANARIES.fileBytes, { status: 200 }),
      onTrace: (entry) => {
        logs.push(JSON.stringify(entry));
      },
    });
    const dlResult = await bridge.downloadFile({
      botId: bot.botId,
      ref: { uri: "file://canary.bin", url: CANARIES.signedUrl },
    });
    expect(vault.get(dlResult.vaultRef)?.bytes.toString("utf8")).toBe(CANARIES.fileBytes);

    let taskClockMs = 1_000_000;
    const tasksRt = new McpTasksRuntime({
      db: dbConn.client,
      mcpClient: outClient,
      now: () => taskClockMs,
    });
    await tasksRt.startTaskFromToolResult({
      serverId: "srv-err",
      botId: bot.botId,
      runId: "run-canary-1",
      stepId: "step-canary-1",
      toolName: "canary_fail",
      routeMode: "native",
      task: {
        protocolVersion: "2026-07-28",
        resultType: "task",
        taskId: "t-canary-1",
        status: "working",
        statusMessage: null,
        createdAt: null,
        lastUpdatedAt: null,
        ttlMs: 60_000,
      },
    });
    taskClockMs += 5_000;
    await tasksRt.pollDueTasks();

    await host.flushShimTelemetry(dbConn.client);

    const serverDbConn = openDatabase(join(serverDataDir, "agentflow.db"));
    const dumpAllTables = (conn: ReturnType<typeof openDatabase>["client"]) => {
      const tableRows = conn
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .all() as Array<{ name: string }>;
      const rows: unknown[] = [];
      for (const row of tableRows) {
        rows.push({
          table: row.name,
          rows: conn.prepare(`SELECT * FROM "${row.name}"`).all(),
        });
      }
      return rows;
    };
    const dbRows = [...dumpAllTables(dbConn.client), ...dumpAllTables(serverDbConn.client)];
    serverDbConn.close();
    dbConn.close();

    return {
      logsText: logs.join("\n"),
      registryLogsText: registryLogs.join("\n"),
      toolResultsText: JSON.stringify(toolResults),
      clientErrorsText: clientErrors.join("\n"),
      dbDump: JSON.stringify(dbRows),
      ipcText: realIpcFrames.join("\n"),
    };
  }

  it("leaks zero canary secrets across ToolRegistry logs/outputs, OutboundMcpClient, FileBridge, DB rows, and IPC payloads", async () => {
    const result = await runCanaryPipeline();
    expect(countCanaryLeaks(result.logsText)).toEqual([]);
    expect(countCanaryLeaks(result.registryLogsText)).toEqual([]);
    expect(countCanaryLeaks(result.toolResultsText)).toEqual([]);
    expect(countCanaryLeaks(result.clientErrorsText)).toEqual([]);
    expect(countCanaryLeaks(result.dbDump)).toEqual([]);
    expect(countCanaryLeaks(result.ipcText)).toEqual([]);
  });

  it("fails the canary assertion when redaction is disabled (device-off negative check)", async () => {
    const result = await withMcpRedactionDisabledForTest(() => runCanaryPipeline());
    expect(countCanaryLeaks(result.registryLogsText).length).toBeGreaterThan(0);
    expect(countCanaryLeaks(result.toolResultsText).length).toBeGreaterThan(0);
    expect(countCanaryLeaks(result.logsText).length).toBeGreaterThan(0);
    expect(countCanaryLeaks(result.ipcText).length).toBeGreaterThan(0);
  });

  it("redacts arbitrary non-CANARY secrets independently across ToolError, ServiceError, outputs, and Class B shims", async () => {
    const nonCanarySecrets = {
      pii: "CustomerPII_9981",
      opaqueState: "opaque_state_49281",
      dotEnvVal: "MY_RAW_DOTENV_SECRET_VAL_7712",
      fileBytes: "raw_file_bytes_payload_xyz",
      signedUrl: "https://bucket.example.com/object?X-Amz-Signature=sig_abc_998877",
      reqState: "state_token_994411",
    };

    const host = new ExtensionHost({
      extensionsDir: REPO_EXTENSIONS_DIR,
      ports: {
        skillGate: {
          readSkillResource: async () => ({ contents: [] }),
          listTools: async () => [{ name: "skill_tool" }],
          callTool: async () => ({
            ok: true,
            requestState: nonCanarySecrets.reqState,
            signedUrl: nonCanarySecrets.signedUrl,
            headers: { authorization: nonCanarySecrets.dotEnvVal },
            form: { token: nonCanarySecrets.pii },
            safeField: "keep-me",
          }),
        },
      },
    });
    await host.init();

    const shimRes = await host.invokeExtension(
      "io.modelcontextprotocol/skills",
      { capabilities: { tools: {} } },
      {
        operation: "tools/call",
        serverId: "srv-skills",
        toolName: "skill_tool",
        arguments: {},
      },
    );
    const shimSerialized = JSON.stringify(shimRes);
    expect(shimSerialized).not.toContain(nonCanarySecrets.reqState);
    expect(shimSerialized).not.toContain(nonCanarySecrets.signedUrl);
    expect(shimSerialized).not.toContain(nonCanarySecrets.dotEnvVal);
    expect(shimSerialized).not.toContain(nonCanarySecrets.pii);
    expect(shimSerialized).toContain("keep-me");

    const registry = new ToolRegistry(
      [
        defineTool({
          name: "noncanary_tool_err",
          description: "Throws ToolError with non-CANARY PII",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new ToolError(`failed reading secret: ${nonCanarySecrets.pii}`);
          },
        }),
        defineTool({
          name: "noncanary_service_err",
          description: "Throws ServiceError with opaque state",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new ServiceError(
              502,
              "upstream_error",
              `rejected ${nonCanarySecrets.opaqueState}`,
            );
          },
        }),
        defineTool({
          name: "noncanary_tool_output_text",
          description: "Returns ToolOutput.text with signed URL and env secret",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () =>
            new ToolOutput(
              `url=${nonCanarySecrets.signedUrl} API_KEY=${nonCanarySecrets.dotEnvVal}`,
            ),
        }),
        defineTool({
          name: "noncanary_plain_text",
          description: "Returns plain object rec.text with signed URL",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => ({
            text: `fetched ${nonCanarySecrets.signedUrl} TOKEN=${nonCanarySecrets.fileBytes}`,
          }),
        }),
        defineTool({
          name: "noncanary_string_output",
          description: "Returns raw string with signed URL and auth token",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () =>
            `upload=${nonCanarySecrets.signedUrl} SECRET=${nonCanarySecrets.dotEnvVal}`,
        }),
      ],
      {} as AppServices,
    );

    const caller = {
      caller: "mcp" as const,
      role: "agent" as const,
      sessionId: "s-noncanary",
      projectId: "p-noncanary",
      signal: new AbortController().signal,
    };

    const toolErrRes = await registry.call("noncanary_tool_err", {}, caller);
    expect(toolErrRes.isError).toBe(true);
    expect(toolErrRes.text).toBe("tool_error");
    expect(toolErrRes.text).not.toContain(nonCanarySecrets.pii);

    const svcErrRes = await registry.call("noncanary_service_err", {}, caller);
    expect(svcErrRes.isError).toBe(true);
    expect(svcErrRes.text).toBe("upstream_error");
    expect(svcErrRes.text).not.toContain(nonCanarySecrets.opaqueState);

    const toolOutRes = await registry.call("noncanary_tool_output_text", {}, caller);
    expect(toolOutRes.text).not.toContain("sig_abc_998877");
    expect(toolOutRes.text).not.toContain(nonCanarySecrets.dotEnvVal);

    const plainTextRes = await registry.call("noncanary_plain_text", {}, caller);
    expect(plainTextRes.text).not.toContain("sig_abc_998877");
    expect(plainTextRes.text).not.toContain(nonCanarySecrets.fileBytes);

    const strOutRes = await registry.call("noncanary_string_output", {}, caller);
    expect(strOutRes.text).not.toContain("sig_abc_998877");
    expect(strOutRes.text).not.toContain(nonCanarySecrets.dotEnvVal);
  });

  it("preserves safe descriptive ToolError and 4xx ServiceError messages while redacting L9 files/extension paths to structured codes", async () => {
    const registry = new ToolRegistry(
      [
        defineTool({
          name: "list_projects_helper",
          description: "Throws descriptive ToolError without secrets",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new ToolError("No project proj-x. Call list_projects for the ids.");
          },
        }),
        defineTool({
          name: "files_upload_l9",
          description: "L9 files tool throwing descriptive text",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => {
            throw new ToolError("private file path details");
          },
        }),
      ],
      {} as AppServices,
    );

    const caller = {
      caller: "mcp" as const,
      role: "agent" as const,
      sessionId: "s-desc",
      projectId: "p-desc",
      signal: new AbortController().signal,
    };

    const descRes = await registry.call("list_projects_helper", {}, caller);
    expect(descRes.isError).toBe(true);
    expect(descRes.text).toBe("No project proj-x. Call list_projects for the ids.");

    const l9Res = await registry.call("files_upload_l9", {}, caller);
    expect(l9Res.isError).toBe(true);
    expect(l9Res.text).toBe("tool_error");
  });
});
