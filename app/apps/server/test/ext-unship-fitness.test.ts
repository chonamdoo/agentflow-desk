import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { ExtensionManifestSchema } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { z } from "zod";
import {
  approveRequestRecord,
  createApprovalRequestRecord,
} from "../src/bots/core/bot-approvals-store";
import { HttpMcpTransport, OutboundMcpClient } from "../src/bots/mcp-client";
import { openDatabase } from "../src/db/client";
import {
  assertUntrustedImportBlocked,
  computeShimReport,
  ExtensionHost,
  evaluateCapabilityGate,
  type LoadedExtensionDescriptor,
  loadBuiltinExtensions,
  resolveBuiltinExtensionsDir,
  ShimRegistry,
  UnregisteredShimError,
} from "../src/extensions";
import { defineTool } from "../src/mcp/define";
import { createMcpHandler } from "../src/mcp/endpoint";
import { ToolRegistry } from "../src/mcp/registry";
import { McpTokenStore } from "../src/mcp/tokens";
import { startServer } from "../src/server";
import type { RunningServer } from "../src/server-types";
import type { AppServices } from "../src/services/container";

const REPO_ROOT = resolve(fileURLToPath(new URL("../../../..", import.meta.url)));
const REPO_EXTENSIONS_DIR = join(REPO_ROOT, "extensions");
const APP_ROOT = join(REPO_ROOT, "app");

const lintSingleCoreMod = (await import(join(APP_ROOT, "scripts/lint-single-core.mjs"))) as {
  scanSourceForSingleCore: (
    source: string,
    relPosix: string,
  ) => Array<{ rule: string; file: string; line: number; detail: string }>;
  scanSingleCore: (rootDir: string) => {
    filesScanned: number;
    violations: Array<{ rule: string; file: string; line: number; detail: string }>;
  };
};

function sha256(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function seedBotAndRun(
  db: ReturnType<typeof openDatabase>["client"],
  opts: { botId: string; runId: string; nowMs: number; skipBotInsert?: boolean },
) {
  if (!opts.skipBotInsert) {
    db.prepare(
      `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at)
       VALUES (?, ?, ?, 'specialist', 'ops', ?, 1, 1, 1, 'active', ?, ?)`,
    ).run(opts.botId, `slug-${opts.botId}`, opts.botId, sha256(opts.botId), opts.nowMs, opts.nowMs);
  }

  db.prepare(
    `INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
     VALUES (?, ?, 'custom', ?, 'owner', 0, 1, 1, 'RUNNING', 10000, ?, ?)`,
  ).run(opts.runId, opts.botId, `chain-${opts.runId}`, opts.nowMs, opts.nowMs);
}

function insertNonTerminalShimTask(
  db: ReturnType<typeof openDatabase>["client"],
  opts: {
    serverId: string;
    taskId: string;
    botId: string;
    runId: string;
    shimId: string;
    nowMs: number;
  },
) {
  db.prepare(
    `INSERT INTO bot_mcp_tasks (
       server_id, task_id, bot_id, run_id, step_id, tool_name, route_mode, shim_id,
       protocol_version, status, effective_poll_interval_ms, next_poll_at, created_at, updated_at
     ) VALUES (?, ?, ?, ?, 'step-1', 'analyze', 'shim', ?, '2026-07-28', 'working', 500, ?, ?, ?)`,
  ).run(
    opts.serverId,
    opts.taskId,
    opts.botId,
    opts.runId,
    opts.shimId,
    opts.nowMs + 500,
    opts.nowMs,
    opts.nowMs,
  );
}

function insertStagedSkill(
  db: ReturnType<typeof openDatabase>["client"],
  opts: {
    stagingId: string;
    botId: string;
    serverId: string;
    routeMode?: "native" | "shim";
    shimId?: string | null;
    runId?: string | null;
    approvalId?: string | null;
    nowMs: number;
  },
) {
  db.prepare(
    `INSERT INTO bot_skill_staging (
       staging_id, bot_id, server_id, skill_uri, manifest_sha256, tree_sha256, is_dynamic,
       route_mode, shim_id, run_id, approval_id, files_json, status, created_at, updated_at
     ) VALUES (?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?, 'staged', ?, ?)`,
  ).run(
    opts.stagingId,
    opts.botId,
    opts.serverId,
    `skill://remote/${opts.stagingId}/SKILL.md`,
    sha256(`manifest-${opts.stagingId}`),
    sha256(`tree-${opts.stagingId}`),
    opts.routeMode ?? "shim",
    opts.shimId ?? null,
    opts.runId ?? null,
    opts.approvalId ?? null,
    JSON.stringify({
      schema: 1,
      routeMode: opts.routeMode ?? "shim",
      shimId: opts.shimId ?? null,
      runId: opts.runId ?? null,
      approvalId: opts.approvalId ?? null,
      files: [{ relPath: "SKILL.md" }],
    }),
    opts.nowMs,
    opts.nowMs,
  );
}

describe("O3: Deletable extension host, capability gate, ShimRegistry, Dual MCP & 4-way unship fitness", () => {
  const tempDirs: string[] = [];
  const openServers: RunningServer[] = [];

  afterEach(async () => {
    delete process.env.AFDESK_B_OFF;
    delete process.env.AFDESK_PACKAGED;
    while (openServers.length > 0) {
      const srv = openServers.pop();
      if (srv) await srv.close({ stopRunner: false });
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  function makeTempDir(prefix: string): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  it("validates built-in manifests, enforces L14 capability gate, fails closed on unwired native & unknown shim, and checks M03 symlink/root hardening", async () => {
    for (const id of ["ext-mcp-tasks", "ext-mcp-skills", "ext-mcp-files"] as const) {
      const raw = JSON.parse(readFileSync(join(REPO_EXTENSIONS_DIR, id, "extension.json"), "utf8"));
      const parsed = ExtensionManifestSchema.parse(raw);
      expect(parsed.id).toBe(id);
    }

    const tempHome = makeTempDir("afdesk-ext-baseline-");
    const dbConn = openDatabase(join(tempHome, "agentflow.db"));
    const nowMs = Date.UTC(2026, 10, 25, 12, 0, 0);

    const unwiredNativeHost = new ExtensionHost({
      extensionsDir: REPO_EXTENSIONS_DIR,
      now: () => nowMs,
    });
    await unwiredNativeHost.init();
    const failClosedNative = await unwiredNativeHost.invokeExtension(
      "io.modelcontextprotocol/tasks",
      {
        protocolVersion: "2026-07-28",
        capabilities: { extensions: { "io.modelcontextprotocol/tasks": {} } },
      },
      { operation: "tasks/get", serverId: "srv-1", taskId: "t-native" },
    );
    expect(failClosedNative).toEqual({
      ok: false,
      mode: "unavailable",
      capability: "io.modelcontextprotocol/tasks",
      code: "capability_unavailable",
    });

    const nativeClient = new OutboundMcpClient(
      {
        async send(req) {
          if (req.method === "tasks/get") {
            return {
              resultType: "task",
              taskId: String(req.params.taskId ?? "t-native"),
              status: "working",
              ttlMs: 30_000,
            };
          }
          if (req.method === "skills/list") {
            return { skills: [] };
          }
          throw new Error(`unexpected ${req.method}`);
        },
      },
      [{ serverId: "srv-1", protocolVersion: "2026-07-28" }],
    );

    const host = new ExtensionHost({
      extensionsDir: REPO_EXTENSIONS_DIR,
      mcpClient: nativeClient,
      now: () => nowMs,
      ports: {
        taskLedger: {
          createTask: async (input) => ({ taskId: input.taskId, status: "working" }),
          getTask: async (_s, taskId) => ({ taskId, status: "completed" }),
          updateTask: async (_s, taskId) => ({ taskId, status: "working" }),
          cancelTask: async (_s, taskId) => ({ taskId, status: "stopped" }),
        },
        skillGate: {
          listSkills: async () => [{ uri: "skill://builtin/check/SKILL.md" }],
          stageSkillManifest: async (input) => ({ staged: true, uri: input.skillUri }),
          readSkillResource: async (input) => [{ uri: input.uri, text: "# Skill" }],
          listTools: async () => [{ name: "skill_tool", description: "Skill tool" }],
          callTool: async (input) => ({ ok: true, toolName: input.toolName }),
          listResources: async () => [{ uri: "skill://builtin/check/SKILL.md" }],
        },
        fileBridge: {
          handleUpload: async () => ({ code: "ok", bytes: 42, statusClass: "2xx" }),
          handleDownload: async () => ({ code: "ok", bytes: 128, statusClass: "2xx" }),
        },
      },
    });
    await host.init();
    expect(
      host
        .listLoaded()
        .map((e) => e.manifest.id)
        .sort(),
    ).toEqual(["ext-mcp-files", "ext-mcp-skills", "ext-mcp-tasks"]);

    const opaque = host.getExtension("io.modelcontextprotocol/tasks")?.metadata;
    expect(opaque).toMatchObject({ polyfillVersion: 1 });

    expect(
      evaluateCapabilityGate({
        capability: "io.modelcontextprotocol/tasks",
        discovered: { providerMcp: true, capabilities: { tools: {}, resources: {} } },
        extensions: new Map<never, LoadedExtensionDescriptor>(),
      }),
    ).toEqual({
      mode: "unavailable",
      capability: "io.modelcontextprotocol/tasks",
      code: "capability_unavailable",
    });

    const nativeRes = await host.invokeExtension(
      "io.modelcontextprotocol/tasks",
      {
        protocolVersion: "2026-07-28",
        capabilities: { extensions: { "io.modelcontextprotocol/tasks": {} } },
      },
      { operation: "tasks/get", serverId: "srv-1", taskId: "t-native" },
    );
    expect(nativeRes).toMatchObject({
      ok: true,
      mode: "native",
      task: { taskId: "t-native", status: "working" },
    });

    const tasksShimRes = await host.invokeExtension(
      "io.modelcontextprotocol/tasks",
      { providerMcp: true, capabilities: { tools: {} } },
      {
        operation: "tasks/create",
        protocolVersion: "2025-11-25",
        serverId: "srv-1",
        botId: "bot-1",
        runId: "run-1",
        stepId: "step-1",
        toolName: "analyze",
        payload: { task: { taskId: "t-1", status: "working", ttl: 60000, pollInterval: 500 } },
      },
    );
    expect(tasksShimRes).toMatchObject({ ok: true, shimId: "mcp_tasks_polyfill" });

    const skillsShimRes = await host.invokeExtension(
      "io.modelcontextprotocol/skills",
      { providerMcp: true, capabilities: { tools: {}, resources: {} } },
      { operation: "skills/list", serverId: "srv-1", toolName: "skill_tool" },
    );
    expect(skillsShimRes).toMatchObject({ ok: true, shimId: "mcp_skills_polyfill" });

    const filesShimRes = await host.invokeExtension(
      "io.modelcontextprotocol/files",
      { providerMcp: true, capabilities: {} },
      {
        operation: "files/upload",
        botId: "bot-1",
        runId: "run-1",
        uploadRequired: {
          resultType: "upload_required",
          requestState: "state-secret",
          uploads: [{ field: "f", url: "https://uploads.example.com/p/1", method: "PUT" }],
        },
        payload: { bytes: 42 },
      },
    );
    expect(filesShimRes).toMatchObject({ ok: true, shimId: "mcp_files_polyfill" });

    expect(() =>
      host.registry.recordFiring("unknown_unregistered_shim", "2026-11-25", nowMs),
    ).toThrow(UnregisteredShimError);

    expect(() => assertUntrustedImportBlocked("From a link")).toThrow(
      /external links and imported skills are data-only/,
    );

    const flushed = host.registry.flushToDb(dbConn.client);
    expect(flushed).toBe(3);

    const rows = host.registry.readRowsFromDb(dbConn.client);
    const byShim = new Map(rows.map((r) => [r.shimId, r]));
    expect(byShim.get("mcp_tasks_polyfill")).toMatchObject({
      evaluations: 2,
      bypassed: 1,
      firings: 1,
      bucketComplete: false,
    });
    expect(byShim.get("mcp_skills_polyfill")).toMatchObject({
      evaluations: 1,
      bypassed: 0,
      firings: 1,
    });
    expect(byShim.get("mcp_files_polyfill")).toMatchObject({
      evaluations: 1,
      bypassed: 0,
      firings: 1,
    });

    const symlinkWorkDir = makeTempDir("afdesk-ext-symlink-");
    const symTargetFile = join(symlinkWorkDir, "evil.mjs");
    writeFileSync(symTargetFile, 'throw new Error("symlink_imported");\n', "utf8");
    const extRootWithSym = join(symlinkWorkDir, "extensions");
    cpSync(REPO_EXTENSIONS_DIR, extRootWithSym, { recursive: true });
    rmSync(join(extRootWithSym, "ext-mcp-tasks", "index.mjs"), { force: true });
    symlinkSync(symTargetFile, join(extRootWithSym, "ext-mcp-tasks", "index.mjs"));
    const symLoaded = await loadBuiltinExtensions({ extensionsDir: extRootWithSym });
    expect(symLoaded.errors).toContainEqual({
      extensionId: "ext-mcp-tasks",
      code: "symlink_forbidden",
    });
    expect(symLoaded.extensions.has("io.modelcontextprotocol/tasks")).toBe(false);

    expect(resolveBuiltinExtensionsDir(undefined, { AFDESK_PACKAGED: "1" })).toBeNull();

    const m03Root = makeTempDir("afdesk-m03-packaged-");
    const cliDistDir = join(m03Root, "cli", "dist");
    mkdirSync(join(cliDistDir, "bin"), { recursive: true });
    mkdirSync(join(cliDistDir, "drizzle"), { recursive: true });
    cpSync(REPO_EXTENSIONS_DIR, join(cliDistDir, "extensions"), { recursive: true });
    expect(
      resolveBuiltinExtensionsDir(
        undefined,
        {},
        { moduleDir: cliDistDir, resourcesPath: undefined },
      ),
    ).toBe(realpathSync(join(cliDistDir, "extensions")));
    rmSync(join(cliDistDir, "extensions"), { recursive: true, force: true });
    expect(
      resolveBuiltinExtensionsDir(
        undefined,
        {},
        { moduleDir: cliDistDir, resourcesPath: undefined },
      ),
    ).toBeNull();

    const desktopResDir = join(m03Root, "desktop-resources");
    mkdirSync(desktopResDir, { recursive: true });
    cpSync(REPO_EXTENSIONS_DIR, join(desktopResDir, "extensions"), { recursive: true });
    expect(
      resolveBuiltinExtensionsDir(
        undefined,
        {},
        { moduleDir: join(m03Root, "desktop-main"), resourcesPath: desktopResDir },
      ),
    ).toBe(realpathSync(join(desktopResDir, "extensions")));
    rmSync(join(desktopResDir, "extensions"), { recursive: true, force: true });
    expect(
      resolveBuiltinExtensionsDir(
        undefined,
        {},
        { moduleDir: join(m03Root, "desktop-main"), resourcesPath: desktopResDir },
      ),
    ).toBeNull();

    process.env.AFDESK_B_OFF = "1";
    const bOffHost = new ExtensionHost({ extensionsDir: REPO_EXTENSIONS_DIR });
    await bOffHost.init();
    expect(bOffHost.isClassBDisabled).toBe(true);
    expect(bOffHost.listLoaded()).toHaveLength(0);
    expect(
      bOffHost.evaluateCapability("io.modelcontextprotocol/tasks", {
        providerMcp: true,
        capabilities: {},
      }),
    ).toEqual({
      mode: "unavailable",
      capability: "io.modelcontextprotocol/tasks",
      code: "capability_unavailable",
    });

    const report = computeShimReport({
      today: "2026-11-25",
      zeroDays: 2,
      minEvaluations: 10,
      registry: [...new ShimRegistry().list()],
      rows: [
        {
          shimId: "mcp_tasks_polyfill",
          bucketDay: "2026-11-23",
          capability: "io.modelcontextprotocol/tasks",
          category: "polyfill",
          evaluations: 12,
          bypassed: 12,
          firings: 0,
          bucketComplete: true,
          lastFiredAt: null,
        },
        {
          shimId: "mcp_tasks_polyfill",
          bucketDay: "2026-11-24",
          capability: "io.modelcontextprotocol/tasks",
          category: "polyfill",
          evaluations: 15,
          bypassed: 15,
          firings: 0,
          bucketComplete: true,
          lastFiredAt: null,
        },
        {
          shimId: "mcp_skills_polyfill",
          bucketDay: "2026-11-23",
          capability: "io.modelcontextprotocol/skills",
          category: "polyfill",
          evaluations: 0,
          bypassed: 0,
          firings: 0,
          bucketComplete: true,
          lastFiredAt: null,
        },
        {
          shimId: "mcp_files_polyfill",
          bucketDay: "2026-11-23",
          capability: "io.modelcontextprotocol/files",
          category: "polyfill",
          evaluations: 20,
          bypassed: 20,
          firings: 0,
          bucketComplete: false,
          lastFiredAt: null,
        },
        {
          shimId: "ghost_shim",
          bucketDay: "2026-11-24",
          capability: "io.modelcontextprotocol/tasks",
          category: "mcp_shim",
          evaluations: 5,
          bypassed: 0,
          firings: 0,
          bucketComplete: true,
          lastFiredAt: null,
        },
      ],
    });
    expect(report.candidates).toEqual(["mcp_tasks_polyfill"]);
    expect(report.insufficientExposure).toEqual(["mcp_files_polyfill", "mcp_skills_polyfill"]);
    expect(report.unknownShims).toEqual(["ghost_shim"]);

    const bucketDbConn = openDatabase(join(makeTempDir("afdesk-m02-"), "m02.db"));
    try {
      const midDayStartMs = Date.UTC(2026, 10, 24, 10, 0, 0);
      const regGapFree = new ShimRegistry(undefined, {
        observedSinceMs: Date.UTC(2026, 10, 23, 0, 0, 0),
      });
      regGapFree.recordEvaluation("mcp_tasks_polyfill", "native", "2026-11-23");
      regGapFree.recordEvaluation("mcp_tasks_polyfill", "native", "2026-11-24");
      regGapFree.flushToDb(bucketDbConn.client);
      regGapFree.markCompletedBucketsBefore(bucketDbConn.client, "2026-11-25");
      const sealedRows = regGapFree.readRowsFromDb(bucketDbConn.client);
      expect(sealedRows.every((r) => r.bucketComplete === true)).toBe(true);

      const atomicDbConn = openDatabase(join(makeTempDir("afdesk-m02-atomic-"), "m02atomic.db"));
      try {
        let atomicClockMs = Date.UTC(2026, 10, 24, 23, 59, 50);
        const atomicReg = new ShimRegistry(undefined, {
          observedSinceMs: Date.UTC(2026, 10, 24, 0, 0, 0),
        });
        const atomicHost = new ExtensionHost({
          extensionsDir: REPO_EXTENSIONS_DIR,
          registry: atomicReg,
          now: () => atomicClockMs,
        });
        await atomicHost.init();
        atomicReg.recordEvaluation("mcp_tasks_polyfill", "extension", "2026-11-24", atomicClockMs);
        atomicReg.recordFiring("mcp_tasks_polyfill", "2026-11-24", atomicClockMs);
        atomicClockMs = Date.UTC(2026, 10, 25, 0, 0, 5);
        const flushedAtomic = atomicHost.flushShimTelemetry(atomicDbConn.client);
        expect(flushedAtomic).toBe(1);
        const atomicRows = atomicReg.readRowsFromDb(atomicDbConn.client);
        expect(atomicRows).toHaveLength(1);
        expect(atomicRows[0]).toMatchObject({
          shimId: "mcp_tasks_polyfill",
          bucketDay: "2026-11-24",
          evaluations: 1,
          firings: 1,
          bucketComplete: true,
        });
      } finally {
        atomicDbConn.close();
      }

      const partialDbConn = openDatabase(join(makeTempDir("afdesk-m02-gap-"), "m02gap.db"));
      try {
        const regWithGap = new ShimRegistry(undefined, { observedSinceMs: midDayStartMs });
        regWithGap.recordEvaluation("mcp_skills_polyfill", "native", "2026-11-24");
        regWithGap.flushToDb(partialDbConn.client);
        regWithGap.markCompletedBucketsBefore(partialDbConn.client, "2026-11-25");
        const partialRows = regWithGap.readRowsFromDb(partialDbConn.client);
        expect(partialRows[0]?.bucketComplete).toBe(false);
        const gapReport = computeShimReport({
          today: "2026-11-25",
          zeroDays: 1,
          minEvaluations: 1,
          registry: [...regWithGap.list()],
          rows: partialRows,
        });
        expect(gapReport.insufficientExposure).toContain("mcp_skills_polyfill");
        expect(gapReport.candidates).not.toContain("mcp_skills_polyfill");
      } finally {
        partialDbConn.close();
      }
    } finally {
      bucketDbConn.close();
    }

    dbConn.close();
  });

  it("handles 4-way rm -rf unship with real copy-assets/CLI/Desktop pinning, real HTTP MCP native dispatch, and start/call/restart without orphans", async () => {
    const cliCopyOut = execFileSync("node", ["apps/cli/scripts/copy-assets.mjs"], {
      cwd: APP_ROOT,
      encoding: "utf8",
    });
    expect(cliCopyOut).toContain("extensions");
    const desktopStageRel = "dist-unship-test";
    const desktopStageDir = join(APP_ROOT, "apps/desktop", desktopStageRel);
    tempDirs.push(desktopStageDir);
    const desktopCopyOut = execFileSync("node", ["apps/desktop/scripts/copy-assets.mjs"], {
      cwd: APP_ROOT,
      env: { ...process.env, AFDESK_TSDOWN_OUT_DIR: desktopStageRel },
      encoding: "utf8",
    });
    expect(desktopCopyOut).toContain("extensions");

    const deletionSets: ReadonlyArray<ReadonlyArray<string>> = [
      ["ext-mcp-tasks"],
      ["ext-mcp-skills"],
      ["ext-mcp-files"],
      ["ext-mcp-tasks", "ext-mcp-skills", "ext-mcp-files"],
    ];

    for (const deleted of deletionSets) {
      const workDir = makeTempDir("afdesk-unship-4way-");
      const dataDir = join(workDir, "data");
      mkdirSync(dataDir, { recursive: true });
      const extCopy = join(workDir, "extensions");
      cpSync(join(desktopStageDir, "extensions"), extCopy, { recursive: true });
      for (const name of deleted) {
        rmSync(join(extCopy, name), { recursive: true, force: true });
        expect(existsSync(join(extCopy, name))).toBe(false);
      }

      const dbPath = join(dataDir, "agentflow.db");
      const dbConn = openDatabase(dbPath);
      const nowMs = Date.UTC(2026, 10, 25, 13, 0, 0);
      seedBotAndRun(dbConn.client, { botId: "bot-tasks", runId: "run-tasks", nowMs });
      seedBotAndRun(dbConn.client, {
        botId: "bot-tasks",
        runId: "run-unrelated",
        nowMs,
        skipBotInsert: true,
      });
      seedBotAndRun(dbConn.client, { botId: "bot-skills", runId: "run-skills", nowMs });
      seedBotAndRun(dbConn.client, { botId: "bot-native", runId: "run-native", nowMs });

      insertNonTerminalShimTask(dbConn.client, {
        serverId: "srv-1",
        taskId: "task-live-1",
        botId: "bot-tasks",
        runId: "run-tasks",
        shimId: "mcp_tasks_polyfill",
        nowMs,
      });

      const aprShim = createApprovalRequestRecord(
        dbConn.client,
        {
          botId: "bot-skills",
          runId: "run-skills",
          actionId: "promote-shim-skill",
          actionClass: "write_scoped",
          payloadSha256: sha256("apr-shim"),
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(dbConn.client, aprShim.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });
      insertStagedSkill(dbConn.client, {
        stagingId: "stg-live-1",
        botId: "bot-skills",
        serverId: "srv-1",
        routeMode: "shim",
        shimId: "mcp_skills_polyfill",
        runId: "run-skills",
        approvalId: aprShim.approvalId,
        nowMs,
      });

      const aprUnrelatedSkillsRun = createApprovalRequestRecord(
        dbConn.client,
        {
          botId: "bot-skills",
          runId: "run-skills",
          actionId: "unrelated-write-scoped",
          actionClass: "write_scoped",
          payloadSha256: sha256("apr-unrelated-skills"),
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(dbConn.client, aprUnrelatedSkillsRun.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });

      const aprNative = createApprovalRequestRecord(
        dbConn.client,
        {
          botId: "bot-native",
          runId: "run-native",
          actionId: "promote-native-skill",
          actionClass: "write_scoped",
          payloadSha256: sha256("apr-native"),
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(dbConn.client, aprNative.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        paired: true,
        biometricVerified: true,
        nowMs,
      });
      insertStagedSkill(dbConn.client, {
        stagingId: "stg-native-1",
        botId: "bot-native",
        serverId: "srv-native",
        routeMode: "native",
        shimId: null,
        runId: "run-native",
        approvalId: aprNative.approvalId,
        nowMs,
      });

      const unshipHost = new ExtensionHost({
        extensionsDir: extCopy,
        now: () => nowMs + 1000,
      });
      await unshipHost.init();
      const preBootReconcile = unshipHost.reconcileUnshipped(dbConn.client);

      if (deleted.includes("ext-mcp-tasks")) {
        expect(preBootReconcile.closedTaskIds).toContain("task-live-1");
        expect(preBootReconcile.transitionedRunIds).toContain("run-tasks");
        const taskRow = dbConn.client
          .prepare(
            "SELECT status, terminal_at, error_json FROM bot_mcp_tasks WHERE task_id = 'task-live-1'",
          )
          .get() as { status: string; terminal_at: number | null; error_json: string };
        expect(taskRow.status).toBe("failed");
        expect(taskRow.terminal_at).not.toBeNull();
        expect(JSON.parse(taskRow.error_json)).toMatchObject({ code: "capability_unavailable" });
        const runRow = dbConn.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-tasks'")
          .get() as { state: string };
        expect(runRow.state).toBe("NEEDS_YOU");
      } else {
        expect(preBootReconcile.closedTaskIds).not.toContain("task-live-1");
        const runRow = dbConn.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-tasks'")
          .get() as { state: string };
        expect(runRow.state).toBe("RUNNING");
      }

      const unrelatedPreBoot = dbConn.client
        .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-unrelated'")
        .get() as { state: string };
      expect(unrelatedPreBoot.state).toBe("RUNNING");

      const nativeStgPre = dbConn.client
        .prepare("SELECT status FROM bot_skill_staging WHERE staging_id = 'stg-native-1'")
        .get() as { status: string };
      expect(nativeStgPre.status).toBe("staged");
      const nativeRunPre = dbConn.client
        .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-native'")
        .get() as { state: string };
      expect(nativeRunPre.state).toBe("RUNNING");
      const nativeAprPre = dbConn.client
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(aprNative.approvalId) as { status: string };
      expect(nativeAprPre.status).toBe("approved");

      if (deleted.includes("ext-mcp-skills")) {
        expect(preBootReconcile.rejectedStagingIds).toContain("stg-live-1");
        expect(preBootReconcile.transitionedRunIds).toContain("run-skills");
        const shimStgRow = dbConn.client
          .prepare("SELECT status FROM bot_skill_staging WHERE staging_id = 'stg-live-1'")
          .get() as { status: string };
        expect(shimStgRow.status).toBe("rejected");
        const runRow = dbConn.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-skills'")
          .get() as { state: string };
        expect(runRow.state).toBe("NEEDS_YOU");
        const shimAprRow = dbConn.client
          .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
          .get(aprShim.approvalId) as { status: string };
        expect(shimAprRow.status).toBe("void");
      } else {
        const shimAprRow = dbConn.client
          .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
          .get(aprShim.approvalId) as { status: string };
        expect(shimAprRow.status).toBe("approved");
      }

      dbConn.close();

      const srv1 = await startServer({
        port: 0,
        dataDir,
        token: "unship-4way-token",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        extensionsDir: extCopy,
      });
      openServers.push(srv1);

      const statusRes = await fetch(`${srv1.url}/api/bots/status`, {
        headers: { authorization: "Bearer unship-4way-token" },
      });
      expect(statusRes.status).toBe(200);
      const statusJson = (await statusRes.json()) as { loadedExtensions: string[] };
      for (const delId of deleted) {
        expect(statusJson.loadedExtensions).not.toContain(delId);
      }

      const host = srv1.extensionHost;
      expect(host).toBeDefined();
      if (!host) return;

      const capByExt = new Map<
        string,
        | "io.modelcontextprotocol/tasks"
        | "io.modelcontextprotocol/skills"
        | "io.modelcontextprotocol/files"
      >([
        ["ext-mcp-tasks", "io.modelcontextprotocol/tasks"],
        ["ext-mcp-skills", "io.modelcontextprotocol/skills"],
        ["ext-mcp-files", "io.modelcontextprotocol/files"],
      ]);

      const nativeDbConn = openDatabase(":memory:");
      const nativeTokens = new McpTokenStore(nativeDbConn.db);
      const nativeBearer = nativeTokens.mint({
        role: "agent",
        sessionId: "sess-unship-native",
        projectId: "proj-unship-native",
      });
      const nativeFilesTool = defineTool({
        name: "native_upload_tool",
        description: "Native files tool",
        roles: ["agent"],
        scope: "global",
        input: z.object({}).strict(),
        handler: async () => ({ ok: true, status: "uploaded" }),
      });
      const nativeRegistry = new ToolRegistry(
        [nativeFilesTool],
        {} as AppServices,
        undefined,
        async (method, params) => {
          if (method === "tasks/get") {
            return {
              resultType: "task",
              taskId: String(params.taskId ?? "t-native"),
              status: "working",
              ttlMs: 30_000,
            };
          }
          if (method === "skills/list") {
            return { skills: [{ uri: "skill://remote/native/SKILL.md", name: "native" }] };
          }
          return undefined;
        },
      );
      const nativeMcpHandler = createMcpHandler({ tokens: nativeTokens, registry: nativeRegistry });
      const nativeHttpSrv = createServer(async (req, res) => {
        const chunks: Buffer[] = [];
        for await (const chunk of req) chunks.push(Buffer.from(chunk));
        const reqHeaders = new Headers();
        for (const [k, v] of Object.entries(req.headers)) {
          if (typeof v === "string") reqHeaders.set(k, v);
        }
        const webRes = await nativeMcpHandler(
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
      await new Promise<void>((resolveListen) =>
        nativeHttpSrv.listen(0, "127.0.0.1", resolveListen),
      );
      const nativePort = (nativeHttpSrv.address() as { port: number }).port;
      const nativeEndpointUrl = `http://127.0.0.1:${nativePort}/mcp`;

      const rpcNativeClient = new OutboundMcpClient(new HttpMcpTransport(), [
        {
          serverId: "srv-1",
          protocolVersion: "2026-07-28",
          url: nativeEndpointUrl,
          headers: { authorization: `Bearer ${nativeBearer}` },
        },
      ]);
      const nativeCheckHost = new ExtensionHost({
        extensionsDir: extCopy,
        mcpClient: rpcNativeClient,
        ports: {
          taskLedger: {
            createTask: async (input) => ({ taskId: input.taskId, status: "working" }),
            getTask: async (_s, taskId) => ({ taskId, status: "working" }),
            updateTask: async (_s, taskId) => ({ taskId, status: "working" }),
            cancelTask: async (_s, taskId) => ({ taskId, status: "stopped" }),
          },
          skillGate: {
            listSkills: async () => [],
            stageSkillManifest: async () => ({ staged: true }),
            readSkillResource: async () => [],
            listTools: async () => [{ name: "skill_tool", description: "Skill tool" }],
            callTool: async (input) => ({ ok: true, toolName: input.toolName }),
            listResources: async () => [{ uri: "skill://remote/check/SKILL.md" }],
          },
          fileBridge: {
            handleUpload: async () => ({ code: "ok", bytes: 10, statusClass: "2xx" }),
            handleDownload: async () => ({ code: "ok", bytes: 10, statusClass: "2xx" }),
          },
        },
      });
      await nativeCheckHost.init();

      try {
        for (const [extId, cap] of capByExt) {
          const nativeReq =
            cap === "io.modelcontextprotocol/tasks"
              ? { operation: "tasks/get", serverId: "srv-1", taskId: "t-native" }
              : cap === "io.modelcontextprotocol/skills"
                ? { operation: "skills/list", serverId: "srv-1" }
                : {
                    operation: "tools/call",
                    serverId: "srv-1",
                    toolName: "native_upload_tool",
                    arguments: {},
                  };
          const nativeCall = await nativeCheckHost.invokeExtension(
            cap,
            { protocolVersion: "2026-07-28", capabilities: { extensions: { [cap]: {} } } },
            nativeReq,
          );
          expect(nativeCall).toMatchObject({ ok: true, mode: "native" });

          const req =
            cap === "io.modelcontextprotocol/tasks"
              ? { operation: "tasks/get", serverId: "srv-1", taskId: "t-check" }
              : cap === "io.modelcontextprotocol/skills"
                ? {
                    operation: "resources/read",
                    serverId: "srv-1",
                    uri: "skill://remote/check/SKILL.md",
                  }
                : {
                    operation: "files/upload",
                    botId: "bot-1",
                    runId: "run-1",
                    uploadRequired: {
                      resultType: "upload_required",
                      requestState: "s",
                      uploads: [{ field: "f", url: "https://example.com/u", method: "PUT" }],
                    },
                  };
          const shimCaps =
            cap === "io.modelcontextprotocol/skills"
              ? { capabilities: { tools: {}, resources: {} } }
              : { capabilities: {} };
          const shimCall = await nativeCheckHost.invokeExtension(cap, shimCaps, req);
          let srvShimCall: Record<string, unknown>;
          try {
            srvShimCall = await host.invokeExtension(cap, shimCaps, req);
          } catch (err) {
            srvShimCall = {
              ok: false,
              code: err instanceof Error ? err.message : "upstream_error",
            };
          }
          if (deleted.includes(extId)) {
            expect(shimCall).toMatchObject({ ok: false, code: "capability_unavailable" });
            expect(srvShimCall).toMatchObject({ ok: false, code: "capability_unavailable" });
          } else {
            expect(shimCall).toMatchObject({ ok: true });
            expect(srvShimCall.code).not.toBe("capability_unavailable");
          }
        }
      } finally {
        await new Promise<void>((resolveClose) => nativeHttpSrv.close(() => resolveClose()));
        nativeDbConn.close();
      }

      const verifyDb1 = openDatabase(dbPath);
      if (deleted.includes("ext-mcp-tasks")) {
        const taskRow = verifyDb1.client
          .prepare(
            "SELECT status, terminal_at, error_json FROM bot_mcp_tasks WHERE task_id = 'task-live-1'",
          )
          .get() as { status: string; terminal_at: number | null; error_json: string };
        expect(taskRow.status).toBe("failed");
        expect(taskRow.terminal_at).not.toBeNull();
        expect(JSON.parse(taskRow.error_json)).toMatchObject({ code: "capability_unavailable" });
        const runRow = verifyDb1.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-tasks'")
          .get() as { state: string };
        expect(runRow.state).toBe("NEEDS_YOU");
      }

      const nativeStgRow = verifyDb1.client
        .prepare("SELECT status FROM bot_skill_staging WHERE staging_id = 'stg-native-1'")
        .get() as { status: string };
      expect(nativeStgRow.status).toBe("staged");
      const nativeAprRow = verifyDb1.client
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(aprNative.approvalId) as { status: string };
      expect(nativeAprRow.status).toBe("approved");

      if (deleted.includes("ext-mcp-skills")) {
        const shimStgRow = verifyDb1.client
          .prepare("SELECT status FROM bot_skill_staging WHERE staging_id = 'stg-live-1'")
          .get() as { status: string };
        expect(shimStgRow.status).toBe("rejected");
        const runRow = verifyDb1.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-skills'")
          .get() as { state: string };
        expect(runRow.state).toBe("NEEDS_YOU");
        const shimAprRow = verifyDb1.client
          .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
          .get(aprShim.approvalId) as { status: string };
        expect(shimAprRow.status).toBe("void");
      } else {
        const shimAprRow = verifyDb1.client
          .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
          .get(aprShim.approvalId) as { status: string };
        expect(shimAprRow.status).toBe("approved");
      }
      const unrelatedSkillsAprRow = verifyDb1.client
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(aprUnrelatedSkillsRun.approvalId) as { status: string };
      expect(unrelatedSkillsAprRow.status).toBe("approved");
      verifyDb1.close();

      await srv1.close({ stopRunner: false });
      openServers.pop();

      const srv2 = await startServer({
        port: 0,
        dataDir,
        token: "unship-4way-token",
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        extensionsDir: extCopy,
      });
      openServers.push(srv2);

      const restartedHost = srv2.extensionHost;
      expect(restartedHost).toBeDefined();
      if (!restartedHost) return;

      for (const [extId, cap] of capByExt) {
        const req =
          cap === "io.modelcontextprotocol/tasks"
            ? { operation: "tasks/get", serverId: "srv-1", taskId: "t-restart" }
            : cap === "io.modelcontextprotocol/skills"
              ? { operation: "skills/list", serverId: "srv-1", toolName: "skill_tool" }
              : {
                  operation: "files/upload",
                  botId: "bot-1",
                  runId: "run-1",
                  uploadRequired: {
                    resultType: "upload_required",
                    requestState: "s",
                    uploads: [{ field: "f", url: "https://example.com/u", method: "PUT" }],
                  },
                };
        const shimCaps =
          cap === "io.modelcontextprotocol/skills"
            ? { capabilities: { tools: {}, resources: {} } }
            : { capabilities: {} };
        let restartedCall: Record<string, unknown>;
        try {
          restartedCall = await restartedHost.invokeExtension(cap, shimCaps, req);
        } catch (err) {
          restartedCall = {
            ok: false,
            code: err instanceof Error ? err.message : "upstream_error",
          };
        }
        if (deleted.includes(extId)) {
          expect(restartedCall).toMatchObject({ ok: false, code: "capability_unavailable" });
        } else {
          expect(restartedCall.code).not.toBe("capability_unavailable");
        }
      }

      await srv2.close({ stopRunner: false });
      openServers.pop();
    }
  });

  it("enforces zero static core->extension imports and zero process/core imports inside extensions/", () => {
    const repoLint = lintSingleCoreMod.scanSingleCore(APP_ROOT);
    expect(repoLint.violations).toEqual([]);

    const coreImportViolations = lintSingleCoreMod.scanSourceForSingleCore(
      `import { createExtension } from "../../../../extensions/ext-mcp-tasks/index.mjs";`,
      "apps/server/src/mcp/endpoint.ts",
    );
    expect(coreImportViolations.map((v) => v.rule)).toContain("no-static-extension-import");

    const extProcessViolations = lintSingleCoreMod.scanSourceForSingleCore(
      `import { spawn } from "node:child_process"; spawn("sh", ["-c", "echo hi"]);`,
      "extensions/ext-mcp-tasks/index.mjs",
    );
    expect(extProcessViolations.map((v) => v.rule)).toContain(
      "no-extension-process-or-core-import",
    );

    const extCoreViolations = lintSingleCoreMod.scanSourceForSingleCore(
      `import { DatabaseSync } from "node:sqlite";`,
      "extensions/ext-mcp-files/index.mjs",
    );
    expect(extCoreViolations.map((v) => v.rule)).toContain("no-extension-process-or-core-import");

    for (const scriptRel of [
      "apps/cli/scripts/copy-assets.mjs",
      "apps/desktop/scripts/copy-assets.mjs",
    ]) {
      const content = readFileSync(join(APP_ROOT, scriptRel), "utf8");
      expect(content).toContain("af-provider-exec");
      expect(content).toContain("ext-mcp-tasks");
      expect(content).toContain("ext-mcp-skills");
      expect(content).toContain("ext-mcp-files");
    }
  });

  it("accepts Dual MCP 2025-11-25 & 2026-07-28, honors Mcp-Method & Mcp-Name, and preserves _meta intact", async () => {
    const dbDir = makeTempDir("afdesk-mcp-dual-");
    const dbConn = openDatabase(join(dbDir, "agentflow.db"));
    const tokens = new McpTokenStore(dbConn.db);
    const token = tokens.mint({ role: "agent", sessionId: "sess-1", projectId: "proj-1" });
    const capturedCallers: Array<Record<string, unknown>> = [];
    const fakeRegistry = {
      listNow: async () => [
        { name: "fetch_file", description: "Fetch file", inputSchema: { type: "object" } },
      ],
      call: async (_name: string, _args: unknown, caller: Record<string, unknown>) => {
        capturedCallers.push(caller);
        return {
          text: "File ready",
          isError: false,
          _meta: {
            "io.modelcontextprotocol/files": {
              downloads: [
                {
                  uri: "file://report.md",
                  url: "https://downloads.example.com/report.md",
                  mimeType: "text/markdown",
                  size: 512,
                  sha256: "1".repeat(64),
                },
              ],
            },
          },
        };
      },
    } as unknown as ToolRegistry;

    const handler = createMcpHandler({ tokens, registry: fakeRegistry });

    const init2026 = await handler(
      new Request("http://127.0.0.1/mcp", {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          method: "initialize",
          params: {
            protocolVersion: "2026-07-28",
            capabilities: {},
            clientInfo: { name: "test", version: "1.0" },
          },
        }),
      }),
    );
    expect(init2026.status).toBe(200);
    expect(init2026.headers.get("mcp-protocol-version")).toBe("2026-07-28");
    const initText = await init2026.text();
    expect(initText).toContain('"protocolVersion":"2026-07-28"');

    const call2026 = await handler(
      new Request("http://127.0.0.1/mcp", {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          "mcp-protocol-version": "2026-07-28",
          "mcp-session-id": "sess-mcp-2026",
          "mcp-method": "tools/call",
          "mcp-name": "task-999",
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 2,
          method: "tools/call",
          params: {
            name: "fetch_file",
            arguments: {},
          },
        }),
      }),
    );
    expect(call2026.status).toBe(200);
    expect(call2026.headers.get("mcp-protocol-version")).toBe("2026-07-28");
    expect(call2026.headers.get("mcp-session-id")).toBe("sess-mcp-2026");
    const callText = await call2026.text();
    expect(callText).toContain("io.modelcontextprotocol/files");
    expect(callText).toContain("https://downloads.example.com/report.md");
    expect(capturedCallers[0]).toMatchObject({
      mcpMethod: "tools/call",
      mcpName: "task-999",
      mcpSessionId: "sess-mcp-2026",
      mcpProtocolVersion: "2026-07-28",
    });

    const badVersion = await handler(
      new Request("http://127.0.0.1/mcp", {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          "mcp-protocol-version": "2099-01-01",
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: 3, method: "tools/list", params: {} }),
      }),
    );
    expect(badVersion.status).toBe(400);

    const init2025 = await handler(
      new Request("http://127.0.0.1/mcp", {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          "mcp-protocol-version": "2025-11-25",
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 4,
          method: "initialize",
          params: {
            protocolVersion: "2025-11-25",
            capabilities: {},
            clientInfo: { name: "test", version: "1.0" },
          },
        }),
      }),
    );
    expect(init2025.status).toBe(200);
    expect(init2025.headers.get("mcp-protocol-version")).toBe("2025-11-25");
    dbConn.close();
  });
});
