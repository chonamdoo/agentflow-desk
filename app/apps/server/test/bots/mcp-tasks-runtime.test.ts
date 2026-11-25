import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { McpFileUploadRequiredWire, McpSkillManifestWire } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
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
import { SkillStagingService } from "../../src/bots/runtime/skill-staging";
import { SkillCatalogStore } from "../../src/bots/scenarios/skill-catalog-store";
import { openDatabase } from "../../src/db/client";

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
    ).rejects.toThrow(/directoryRead/i);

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

    const sentHeaders: Record<string, string>[] = [];
    const httpTransport = new HttpMcpTransport({
      resolveEndpoint: () => ({ url: "https://mcp.example.com/rpc" }),
      fetchFn: (async (_url, init) => {
        sentHeaders.push((init?.headers ?? {}) as Record<string, string>);
        return new Response(JSON.stringify({ jsonrpc: "2.0", id: 1, result: { skills: [] } }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }) as typeof fetch,
    });
    const httpClient = new OutboundMcpClient(httpTransport, [
      { serverId: "srv-http", protocolVersion: "2026-07-28", sessionId: "sess-hdr" },
    ]);
    await httpClient.skillsList("srv-http");
    expect(sentHeaders[0]?.["mcp-protocol-version"]).toBe("2026-07-28");
    expect(sentHeaders[0]?.["mcp-session-id"]).toBe("sess-hdr");
    expect(sentHeaders[0]?.["mcp-method"]).toBe("skills/list");
  });

  it("enforces poll batch <= 25, effective_poll_interval_ms, expiry recheck, late CAS, and split approval + O6 restart reconcile", async () => {
    const { opened, db, bot, runId } = setupBotAndRun();
    try {
      let nowMs = 1_000_000;
      const calls: Array<{ method: string; taskId: string }> = [];
      let remotePhase: "working" | "input_required" | "after_crash_working" | "completed" =
        "working";
      let throwOnExpiryCheck = false;

      const client = new OutboundMcpClient(
        {
          async send(req) {
            const taskId = String(req.params.taskId ?? "");
            calls.push({ method: req.method, taskId });
            if (req.method === "tasks/get") {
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
        mcpClient: client,
        localPollIntervalMs: 400,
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

      const aprRow = db
        .prepare("SELECT approval_id, tainted FROM bot_approvals WHERE approval_id = ?")
        .get(inputTask?.needsYouCardId ?? "") as { approval_id: string; tainted: number };
      expect(aprRow.tainted).toBe(1);

      approveRequestRecord(db, aprRow.approval_id, {
        approvedBy: "owner-1",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });

      const crashRes = await tasksRt.submitTaskApprovalResponse({
        serverId: "srv-a",
        taskId: "t-1",
        approvalId: aprRow.approval_id,
        botId: bot.botId,
        runId,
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

      calls.length = 0;
      remotePhase = "after_crash_working";
      const restartedTasksRt = new McpTasksRuntime({
        db,
        mcpClient: client,
        localPollIntervalMs: 400,
        now: () => nowMs,
      });
      const restartedDriver = new P45RunDriver({
        db,
        clock: { nowMs: () => nowMs },
        mcpTasksRuntime: restartedTasksRt,
      });
      const recRes = await restartedDriver.drainOnce();
      expect(recRes.polledMcpTasks).toBeGreaterThanOrEqual(1);
      expect(calls.some((c) => c.method === "tasks/get" && c.taskId === "t-1")).toBe(true);
      expect(calls.some((c) => c.method === "tasks/update")).toBe(false);
      expect(calls.some((c) => c.method === "tools/call")).toBe(false);

      const reconciled = restartedTasksRt.store.getTask("srv-a", "t-1");
      expect(reconciled?.sendIntentState).toBe("acked");
      expect(reconciled?.status).toBe("working");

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
    } finally {
      opened.close();
    }
  });

  it("handles E-Stop cooperative cancel once (O7, L5), L3 shim disappearance, and restore transition", async () => {
    const { opened, db, botStore, bot, runId } = setupBotAndRun();
    try {
      let nowMs = 5_000_000;
      const cancelCalls: string[] = [];
      let estopped = false;
      const client = new OutboundMcpClient(
        {
          async send(req) {
            if (req.method === "tasks/cancel") {
              cancelCalls.push(String(req.params.taskId));
              return {
                resultType: "complete",
                taskId: String(req.params.taskId),
                status: "cancelled",
                ttlMs: null,
              };
            }
            if (req.method === "tasks/get") {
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
      expect(estopRes?.afAbortCalls).toBe(0);
      expect(cancelCalls).toEqual(["t-estop-1"]);

      const estopResRepeat = await driver.handleEstop();
      expect(estopResRepeat?.cancelAttempted).toBe(0);
      expect(cancelCalls).toEqual(["t-estop-1"]);

      const stoppedRow = tasksRt.store.getTask("srv-estop", "t-estop-1");
      expect(stoppedRow?.status).toBe("stopped");
      expect(stoppedRow?.stopRequestedAt).not.toBeNull();
      const runAfterEstop = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get(runId) as { state: string };
      expect(runAfterEstop.state).toBe("ESTOPPED");

      botStore.clearEstop({ clearedBy: "owner-1", channel: "desktop" });
      estopped = false;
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
                    { uri, text: serveCorrupt ? skillMd.replace("safely", "unsafe") : skillMd },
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
      const promoteSha = sha256Hex(
        JSON.stringify([
          "skill_stage_promote",
          okStage.staged.botId,
          okStage.staged.serverId,
          okStage.staged.skillUri,
          okStage.staged.manifestSha256,
          okStage.staged.treeSha256,
        ]),
      );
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

      dynamicMode = true;
      const dynStage = await staging.stageAndVerifyFromMcp({
        botId: bot.botId,
        serverId: "srv-skills",
        skillUri: "skill://remote/pr-review/SKILL.md",
        extraResourceUris: ["skill://remote/pr-review/scripts/run.sh"],
      });
      expect(dynStage.ok).toBe(true);
      if (!dynStage.ok) return;
      expect(dynStage.staged.isDynamic).toBe(true);

      const dynPromoteSha = sha256Hex(
        JSON.stringify([
          "skill_stage_promote",
          dynStage.staged.botId,
          dynStage.staged.serverId,
          dynStage.staged.skillUri,
          dynStage.staged.manifestSha256,
          dynStage.staged.treeSha256,
        ]),
      );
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
      const bridge = new McpFileBridge({
        db,
        persistedEstop: {
          readEstopState: () => ({ estopped: false, estopEpoch: 1 }),
        },
        ssrfOptions: {
          resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
        },
        fetchFn: async (url) => {
          if (url.includes("redirect")) {
            return new Response(null, { status: 302, headers: { location: "https://evil.test/" } });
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
      expect(dlOk.bytes.toString("utf8")).toBe("hello-file-bytes");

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
    } finally {
      opened.close();
    }
  });
});
