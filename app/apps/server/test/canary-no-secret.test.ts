import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";
import {
  ExtensionHost,
  redactMcpError,
  redactMcpTarget,
  withMcpRedactionDisabledForTest,
} from "../src/extensions";
import { createMcpHandler } from "../src/mcp/endpoint";
import type { ToolRegistry } from "../src/mcp/registry";
import { McpTokenStore } from "../src/mcp/tokens";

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
    dbDump: string;
    ipcText: string;
  }> {
    const workDir = mkdtempSync(join(tmpdir(), "afdesk-canary-o4-"));
    tempDirs.push(workDir);
    const dbConn = openDatabase(join(workDir, "agentflow.db"));
    const logs: string[] = [];
    const ipcPayloads: unknown[] = [];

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

    const tokens = new McpTokenStore(dbConn.db);
    const bearer = tokens.mint({ role: "agent", sessionId: "s-canary", projectId: "p-canary" });
    const failingRegistry = {
      listNow: async () => [],
      call: async () => {
        throw new Error(
          `leaked ${CANARIES.signedUrl} ${CANARIES.headerSecret} ${CANARIES.requestState} ${CANARIES.fileBytes} ${CANARIES.dotEnvSecret} ${CANARIES.authJsonSecret}`,
        );
      },
    } as unknown as ToolRegistry;

    const handler = createMcpHandler({
      tokens,
      registry: failingRegistry,
      log: (msg) => logs.push(msg),
    });

    const resp = await handler(
      new Request("http://127.0.0.1/mcp", {
        method: "POST",
        headers: {
          authorization: `Bearer ${bearer}`,
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          "mcp-protocol-version": "2026-07-28",
          "x-canary-header": CANARIES.headerSecret,
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          method: "tools/call",
          params: { name: "broken", arguments: {} },
        }),
      }),
    );
    ipcPayloads.push({ channel: "mcp.response", body: await resp.text() });

    host.registry.flushToDb(dbConn.client);
    const dbRows = dbConn.client.prepare("SELECT * FROM shim_firings").all();
    const taskRows = dbConn.client.prepare("SELECT * FROM bot_mcp_tasks").all();
    const stagingRows = dbConn.client.prepare("SELECT * FROM bot_skill_staging").all();
    dbConn.close();

    return {
      logsText: logs.join("\n"),
      dbDump: JSON.stringify({ dbRows, taskRows, stagingRows }),
      ipcText: JSON.stringify(ipcPayloads),
    };
  }

  it("produces 0 canary leaks in logs, SQLite DB, and IPC payloads", async () => {
    const result = await runCanaryPipeline();
    expect(result.logsText).toContain("target_ref");
    expect(countCanaryLeaks(result.logsText)).toEqual([]);
    expect(countCanaryLeaks(result.dbDump)).toEqual([]);
    expect(countCanaryLeaks(result.ipcText)).toEqual([]);
  });

  it("fails the canary assertion when redaction is disabled (device-off negative check)", async () => {
    const result = await withMcpRedactionDisabledForTest(() => runCanaryPipeline());
    const leakedInLogs = countCanaryLeaks(result.logsText);
    const leakedInIpc = countCanaryLeaks(result.ipcText);
    expect(leakedInLogs.length).toBeGreaterThan(0);
    expect(leakedInIpc.length).toBeGreaterThan(0);
  });
});
