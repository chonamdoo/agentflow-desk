import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { recoverBotPlatformOnBoot } from "../src/bots/p45-wiring/adapters";
import { createBotRunRuntime } from "../src/bots/runtime/bot-run-shared";
import { ExtensionHost } from "../src/extensions";
import { startServer } from "../src/server";
import type { RunningServer } from "../src/server-types";

const TOKEN = "p5-wave2-integration-token";

function authHeaders(extra: Record<string, string> = {}): Record<string, string> {
  return {
    authorization: `Bearer ${TOKEN}`,
    "content-type": "application/json",
    ...extra,
  };
}

describe("P5 Wave 2 server integration and AFDESK_B_OFF=1 matrix", () => {
  const dirs: string[] = [];
  const servers: RunningServer[] = [];
  const origBOff = process.env.AFDESK_B_OFF;

  function makeTempDir(): string {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-p5-w2-"));
    dirs.push(dir);
    return dir;
  }

  afterEach(async () => {
    if (origBOff === undefined) {
      delete process.env.AFDESK_B_OFF;
    } else {
      process.env.AFDESK_B_OFF = origBOff;
    }
    while (servers.length > 0) {
      const srv = servers.pop();
      if (srv) await srv.close({ stopRunner: false });
    }
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("loads all 3 built-in extensions by default and exposes all Wave 1 bot endpoints", async () => {
    delete process.env.AFDESK_B_OFF;
    const dataDir = makeTempDir();
    const srv = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    servers.push(srv);

    expect(srv.extensionHost).toBeDefined();
    expect(srv.services.extensionHost).toBe(srv.extensionHost);
    expect(srv.botPlatform?.extensionHost).toBe(srv.extensionHost);
    expect(srv.extensionHost?.isClassBDisabled).toBe(false);
    expect(
      srv.extensionHost
        ?.listLoaded()
        .map((e) => e.manifest.id)
        .sort(),
    ).toEqual(["ext-mcp-files", "ext-mcp-skills", "ext-mcp-tasks"]);
    expect(srv.extensionHost?.isShimLoaded("mcp_tasks_polyfill")).toBe(true);

    const statusRes = await fetch(`${srv.url}/api/bots/status`, { headers: authHeaders() });
    expect(statusRes.status).toBe(200);
    const statusJson = (await statusRes.json()) as {
      classBEnabled: boolean;
      classBDisabled: boolean;
      loadedExtensions: string[];
    };
    expect(statusJson.classBEnabled).toBe(true);
    expect(statusJson.classBDisabled).toBe(false);
    expect([...statusJson.loadedExtensions].sort()).toEqual([
      "ext-mcp-files",
      "ext-mcp-skills",
      "ext-mcp-tasks",
    ]);

    const templatesRes = await fetch(`${srv.url}/api/bots/templates`, { headers: authHeaders() });
    expect(templatesRes.status).toBe(200);
    const templatesJson = (await templatesRes.json()) as { templates: unknown[] };
    expect(templatesJson.templates.length).toBe(17);

    const rolePacksRes = await fetch(`${srv.url}/api/bots/role-packs`, { headers: authHeaders() });
    expect(rolePacksRes.status).toBe(200);
    const rolePacksJson = (await rolePacksRes.json()) as { packs: unknown[] };
    expect(rolePacksJson.packs.length).toBe(6);

    const createOptsRes = await fetch(`${srv.url}/api/bots/create-options`, {
      headers: authHeaders(),
    });
    expect(createOptsRes.status).toBe(200);
    const createOptsJson = (await createOptsRes.json()) as {
      hosts: Array<{ hostId: string }>;
      agents: Array<{ harness: string; tier: string }>;
    };
    expect(createOptsJson.hosts.some((h) => h.hostId === "local")).toBe(true);
    expect(createOptsJson.agents.every((a) => a.tier !== "external")).toBe(true);

    const hostsRes = await fetch(`${srv.url}/api/bots/hosts`, { headers: authHeaders() });
    expect(hostsRes.status).toBe(200);

    const boardRes = await fetch(`${srv.url}/api/bots/board`, { headers: authHeaders() });
    expect(boardRes.status).toBe(200);
    const boardJson = (await boardRes.json()) as { epoch: number; seq: number; rows: unknown[] };
    expect(typeof boardJson.epoch).toBe("number");
    expect(Array.isArray(boardJson.rows)).toBe(true);

    const draftRes = await fetch(`${srv.url}/api/bots/draft`, {
      method: "POST",
      headers: authHeaders(),
      body: JSON.stringify({ text: "매일 오전 PR 요약 초안을 만들어줘" }),
    });
    expect(draftRes.status).toBe(200);
  });

  it("loads zero extension modules when AFDESK_B_OFF=1 while core routes and native MCP stay operational", async () => {
    process.env.AFDESK_B_OFF = "1";
    const dataDir = makeTempDir();
    const srv = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    servers.push(srv);

    expect(srv.extensionHost?.isClassBDisabled).toBe(true);
    expect(srv.extensionHost?.listLoaded()).toEqual([]);
    expect(srv.extensionHost?.isShimLoaded("mcp_tasks_polyfill")).toBe(false);
    expect(srv.extensionHost?.isShimLoaded("mcp_skills_polyfill")).toBe(false);
    expect(srv.extensionHost?.isShimLoaded("mcp_files_polyfill")).toBe(false);

    const nativeDecision = srv.extensionHost?.evaluateCapability("io.modelcontextprotocol/tasks", {
      capabilities: { extensions: { "io.modelcontextprotocol/tasks": {} } },
    });
    expect(nativeDecision?.mode).toBe("native");

    const shimDecision = srv.extensionHost?.evaluateCapability("io.modelcontextprotocol/tasks", {
      capabilities: { extensions: {} },
    });
    expect(shimDecision?.mode).toBe("unavailable");

    const statusRes = await fetch(`${srv.url}/api/bots/status`, { headers: authHeaders() });
    expect(statusRes.status).toBe(200);
    const statusJson = (await statusRes.json()) as {
      classBEnabled: boolean;
      classBDisabled: boolean;
      loadedExtensions: string[];
    };
    expect(statusJson.classBEnabled).toBe(false);
    expect(statusJson.classBDisabled).toBe(true);
    expect(statusJson.loadedExtensions).toEqual([]);

    const healthRes = await fetch(`${srv.url}/api/health`);
    expect(healthRes.status).toBe(200);

    const templatesRes = await fetch(`${srv.url}/api/bots/templates`, { headers: authHeaders() });
    expect(templatesRes.status).toBe(200);

    const boardRes = await fetch(`${srv.url}/api/bots/board`, { headers: authHeaders() });
    expect(boardRes.status).toBe(200);
  });

  it("wires E-Stop to subscriptions abort and MCP task stop, and unship-guard on boot recovery", async () => {
    delete process.env.AFDESK_B_OFF;
    const dataDir = makeTempDir();
    const srv = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    servers.push(srv);

    const db = srv.database.client;
    const now = Date.now();
    const sha = "a".repeat(64);
    db.prepare(
      `INSERT INTO bots (
         bot_id, slug, display_name, kind, role, soul_sha256,
         autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run("bot-w2", "bot-w2", "Wave2 Bot", "specialist", "ops", sha, 1, 1, 1, "active", now, now);

    const runtime = createBotRunRuntime(db, { get: () => null }, () => now);
    runtime.createRun({
      runId: "run-w2-estop",
      botId: "bot-w2",
      domain: "custom",
      chainId: "chain-w2-1",
      rootPrincipal: "manual",
      taint: false,
      authorityCeiling: 1,
      policyEpoch: 1,
    });
    runtime.transitionRun("run-w2-estop", "PRECHECK", { reasonCode: "test" });
    runtime.transitionRun("run-w2-estop", "RUNNING", { reasonCode: "test" });

    db.prepare(
      `INSERT INTO bot_mcp_tasks (
         server_id, task_id, bot_id, run_id, step_id, tool_name,
         route_mode, shim_id, protocol_version, status,
         effective_poll_interval_ms, next_poll_at, result_is_error,
         created_at, updated_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      "srv-w2",
      "task-w2-estop",
      "bot-w2",
      "run-w2-estop",
      "step-1",
      "demo.tool",
      "shim",
      "mcp_tasks_polyfill",
      "2026-07-28",
      "working",
      500,
      now + 500,
      0,
      now,
      now,
    );

    const sub = srv.botPlatform?.subscriptions.open({
      subscriptionId: "sub-w2-1",
      botId: "bot-w2",
      routineId: "routine-w2-1",
      source: "watch",
    });
    expect(sub?.getState()).toBe("open");

    const estopRes = await fetch(`${srv.url}/api/bots/estop`, {
      method: "POST",
      headers: authHeaders(),
      body: JSON.stringify({ active: true, reason: "wave2_test" }),
    });
    expect(estopRes.status).toBe(200);
    const estopJson = (await estopRes.json()) as {
      estop: boolean;
      mcpTaskEstop?: {
        cancelAttempted: number;
        cancelSucceeded: number;
        stoppedTasks: number;
        afAbortCalls: number;
      };
    };
    expect(estopJson.estop).toBe(true);
    expect(estopJson.mcpTaskEstop?.afAbortCalls).toBe(0);
    expect(estopJson.mcpTaskEstop?.cancelAttempted).toBe(1);
    expect(estopJson.mcpTaskEstop?.cancelSucceeded).toBe(0);
    expect(estopJson.mcpTaskEstop?.stoppedTasks).toBe(0);
    expect(sub?.getState()).toBe("closed");

    const stoppedTask = db
      .prepare("SELECT status, stop_requested_at, terminal_at FROM bot_mcp_tasks WHERE task_id = ?")
      .get("task-w2-estop") as {
      status: string;
      stop_requested_at: number | null;
      terminal_at: number | null;
    };
    expect(stoppedTask.status).toBe("working");
    expect(stoppedTask.stop_requested_at).not.toBeNull();
    expect(stoppedTask.terminal_at).toBeNull();

    db.prepare("UPDATE desk_flags SET value = '0' WHERE key = 'estop'").run();
    runtime.createRun({
      runId: "run-w2-unship",
      botId: "bot-w2",
      domain: "custom",
      chainId: "chain-w2-2",
      rootPrincipal: "manual",
      taint: false,
      authorityCeiling: 1,
      policyEpoch: 1,
    });
    runtime.transitionRun("run-w2-unship", "PRECHECK", { reasonCode: "test" });
    runtime.transitionRun("run-w2-unship", "RUNNING", { reasonCode: "test" });

    db.prepare(
      `INSERT INTO bot_mcp_tasks (
         server_id, task_id, bot_id, run_id, step_id, tool_name,
         route_mode, shim_id, protocol_version, status,
         effective_poll_interval_ms, next_poll_at, result_is_error,
         created_at, updated_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      "srv-w2",
      "task-w2-unship",
      "bot-w2",
      "run-w2-unship",
      "step-2",
      "demo.tool",
      "shim",
      "mcp_tasks_polyfill",
      "2026-07-28",
      "working",
      500,
      now + 500,
      0,
      now,
      now,
    );

    const bOffHost = new ExtensionHost({ classBEnabled: false });
    await bOffHost.init();
    const recovery = recoverBotPlatformOnBoot({
      db,
      homeDir: dataDir,
      extensionHost: bOffHost,
    });
    expect(recovery.unshipReconcile?.closedTaskIds).toContain("task-w2-unship");
    expect(recovery.unshipReconcile?.transitionedRunIds).toContain("run-w2-unship");

    const runRow = db
      .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
      .get("run-w2-unship") as { state: string };
    expect(runRow.state).toBe("NEEDS_YOU");
  });
});
