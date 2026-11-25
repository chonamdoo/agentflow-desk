import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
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
import { defineTool } from "../src/mcp/define";
import { createMcpHandler } from "../src/mcp/endpoint";
import { ToolRegistry } from "../src/mcp/registry";
import { McpTokenStore } from "../src/mcp/tokens";
import type { AppServices } from "../src/services/container";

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
    const dbConn = openDatabase(join(workDir, "agentflow.db"));
    const logs: string[] = [];
    const registryLogs: string[] = [];
    const toolResults: unknown[] = [];
    const clientErrors: string[] = [];
    const ipcPayloads: unknown[] = [];
    const vault = new MemoryArtifactVault();

    const host = new ExtensionHost({
      extensionsDir: REPO_EXTENSIONS_DIR,
      onLog: (record) => {
        logs.push(JSON.stringify(record));
        ipcPayloads.push({ channel: "bot.ext.telemetry", record });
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
    ipcPayloads.push({ channel: "files.audit", record: directRedacted });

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
    ipcPayloads.push({ channel: "link.error", record: errorRedacted });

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

    const canaryBlob = `${CANARIES.signedUrl} ${CANARIES.headerSecret} ${CANARIES.requestState} ${CANARIES.fileBytes} ${CANARIES.dotEnvSecret} ${CANARIES.authJsonSecret}`;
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
          name: "canary_state",
          description: "Returns plain object with requestState",
          roles: ["agent"],
          scope: "global",
          input: z.object({}).strict(),
          handler: async () => ({
            ok: true,
            requestState: CANARIES.requestState,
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

    const stateCallResult = await registry.call(
      "canary_state",
      {},
      {
        caller: "mcp",
        role: "agent",
        sessionId: "s-canary",
        projectId: "p-canary",
        signal: new AbortController().signal,
      },
    );
    toolResults.push(stateCallResult);
    expect(stateCallResult.text).not.toContain(CANARIES.requestState);

    const failCallResult = await registry.call(
      "canary_fail",
      {},
      {
        caller: "mcp",
        role: "agent",
        sessionId: "s-canary",
        projectId: "p-canary",
        signal: new AbortController().signal,
      },
    );
    toolResults.push(failCallResult);

    const handler = createMcpHandler({
      tokens,
      registry,
      log: (msg) => {
        logs.push(msg);
        ipcPayloads.push({ channel: "mcp.handler.log", msg });
      },
    });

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
          id: 99,
          method: "tools/call",
          params: { name: "canary_fail", arguments: {} },
        }),
      }),
    );
    const respBody = await resp.text();
    ipcPayloads.push({ channel: "mcp.http.response", status: resp.status, body: respBody });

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
        ipcPayloads.push({ channel: "file_bridge.trace", entry });
      },
    });
    const dlResult = await bridge.downloadFile({
      botId: bot.botId,
      ref: { uri: "file://canary.bin", url: CANARIES.signedUrl },
    });
    ipcPayloads.push({ channel: "file_bridge.download", dlResult });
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

    const tableRows = dbConn.client
      .prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
      )
      .all() as Array<{ name: string }>;
    const dbRows: unknown[] = [];
    for (const row of tableRows) {
      dbRows.push({
        table: row.name,
        rows: dbConn.client.prepare(`SELECT * FROM "${row.name}"`).all(),
      });
    }
    dbConn.close();

    return {
      logsText: logs.join("\n"),
      registryLogsText: registryLogs.join("\n"),
      toolResultsText: JSON.stringify(toolResults),
      clientErrorsText: clientErrors.join("\n"),
      dbDump: JSON.stringify(dbRows),
      ipcText: JSON.stringify(ipcPayloads),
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
});
