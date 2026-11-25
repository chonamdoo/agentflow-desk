import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { ExtensionManifestSchema } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";
import {
  assertUntrustedImportBlocked,
  computeShimReport,
  ExtensionHost,
  evaluateCapabilityGate,
  type LoadedExtensionDescriptor,
  ShimRegistry,
  UnregisteredShimError,
} from "../src/extensions";
import { createMcpHandler } from "../src/mcp/endpoint";
import type { ToolRegistry } from "../src/mcp/registry";
import { McpTokenStore } from "../src/mcp/tokens";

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
  opts: { botId: string; runId: string; nowMs: number },
) {
  db.prepare(
    `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at)
     VALUES (?, ?, ?, 'specialist', 'ops', ?, 1, 1, 1, 'active', ?, ?)`,
  ).run(opts.botId, `slug-${opts.botId}`, opts.botId, sha256(opts.botId), opts.nowMs, opts.nowMs);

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
  opts: { stagingId: string; botId: string; serverId: string; shimId: string; nowMs: number },
) {
  db.prepare(
    `INSERT INTO bot_skill_staging (
       staging_id, bot_id, server_id, skill_uri, manifest_sha256, tree_sha256, is_dynamic, files_json, status, created_at, updated_at
     ) VALUES (?, ?, ?, 'skill://remote/test/SKILL.md', ?, ?, 0, ?, 'staged', ?, ?)`,
  ).run(
    opts.stagingId,
    opts.botId,
    opts.serverId,
    sha256("manifest"),
    sha256("tree"),
    JSON.stringify({ routeMode: "shim", shimId: opts.shimId, files: ["SKILL.md"] }),
    opts.nowMs,
    opts.nowMs,
  );
}

describe("O3: Deletable extension host, capability gate, ShimRegistry, Dual MCP & 4-way unship fitness", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    delete process.env.AFDESK_B_OFF;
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

  it("validates built-in manifests, enforces L14 capability gate, fails closed on unknown shim, and passes opaque metadata", async () => {
    for (const id of ["ext-mcp-tasks", "ext-mcp-skills", "ext-mcp-files"] as const) {
      const raw = JSON.parse(readFileSync(join(REPO_EXTENSIONS_DIR, id, "extension.json"), "utf8"));
      const parsed = ExtensionManifestSchema.parse(raw);
      expect(parsed.id).toBe(id);
    }

    const tempHome = makeTempDir("afdesk-ext-baseline-");
    const dbConn = openDatabase(join(tempHome, "agentflow.db"));
    const nowMs = Date.UTC(2026, 10, 25, 12, 0, 0);

    const host = new ExtensionHost({
      extensionsDir: REPO_EXTENSIONS_DIR,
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
      { operation: "tasks/get" },
    );
    expect(nativeRes).toMatchObject({ ok: true, mode: "native" });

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
      { providerMcp: true, capabilities: { resources: {} } },
      { operation: "skills/list", serverId: "srv-1" },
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

    dbConn.close();
  });

  it("handles 4-way rm -rf unship cleanly without orphans or silent fallback, preserving remaining shims and native", async () => {
    const deletionSets: ReadonlyArray<ReadonlyArray<string>> = [
      ["ext-mcp-tasks"],
      ["ext-mcp-skills"],
      ["ext-mcp-files"],
      ["ext-mcp-tasks", "ext-mcp-skills", "ext-mcp-files"],
    ];

    for (const deleted of deletionSets) {
      const workDir = makeTempDir("afdesk-unship-4way-");
      const extCopy = join(workDir, "extensions");
      cpSync(REPO_EXTENSIONS_DIR, extCopy, { recursive: true });
      for (const name of deleted) {
        rmSync(join(extCopy, name), { recursive: true, force: true });
        expect(existsSync(join(extCopy, name))).toBe(false);
      }

      const dbConn = openDatabase(join(workDir, "agentflow.db"));
      const nowMs = Date.UTC(2026, 10, 25, 13, 0, 0);
      seedBotAndRun(dbConn.client, { botId: "bot-tasks", runId: "run-tasks", nowMs });
      seedBotAndRun(dbConn.client, { botId: "bot-skills", runId: "run-skills", nowMs });
      insertNonTerminalShimTask(dbConn.client, {
        serverId: "srv-1",
        taskId: "task-live-1",
        botId: "bot-tasks",
        runId: "run-tasks",
        shimId: "mcp_tasks_polyfill",
        nowMs,
      });
      insertStagedSkill(dbConn.client, {
        stagingId: "stg-live-1",
        botId: "bot-skills",
        serverId: "srv-1",
        shimId: "mcp_skills_polyfill",
        nowMs,
      });

      const host = new ExtensionHost({
        extensionsDir: extCopy,
        now: () => nowMs + 1000,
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
          },
          fileBridge: {
            handleUpload: async () => ({ code: "ok", bytes: 10, statusClass: "2xx" }),
            handleDownload: async () => ({ code: "ok", bytes: 10, statusClass: "2xx" }),
          },
        },
      });
      await host.init();

      const reconcile = host.reconcileUnshipped(dbConn.client);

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

      for (const [extId, cap] of capByExt) {
        const nativeCall = await host.invokeExtension(
          cap,
          { protocolVersion: "2026-07-28", capabilities: { extensions: { [cap]: {} } } },
          { operation: "noop" },
        );
        expect(nativeCall).toMatchObject({ ok: true, mode: "native" });

        const req =
          cap === "io.modelcontextprotocol/tasks"
            ? { operation: "tasks/get", serverId: "srv-1", taskId: "t-check" }
            : cap === "io.modelcontextprotocol/skills"
              ? { operation: "skills/list", serverId: "srv-1" }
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
        const shimCall = await host.invokeExtension(cap, { capabilities: {} }, req);
        if (deleted.includes(extId)) {
          expect(shimCall).toMatchObject({ ok: false, code: "capability_unavailable" });
        } else {
          expect(shimCall).toMatchObject({ ok: true });
        }
      }

      if (deleted.includes("ext-mcp-tasks")) {
        expect(reconcile.closedTaskIds).toContain("task-live-1");
        expect(reconcile.transitionedRunIds).toContain("run-tasks");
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
        expect(reconcile.closedTaskIds).not.toContain("task-live-1");
        const runRow = dbConn.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-tasks'")
          .get() as { state: string };
        expect(runRow.state).toBe("RUNNING");
      }

      if (deleted.includes("ext-mcp-skills")) {
        expect(reconcile.rejectedStagingIds).toContain("stg-live-1");
        expect(reconcile.transitionedRunIds).toContain("run-skills");
        const runRow = dbConn.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-skills'")
          .get() as { state: string };
        expect(runRow.state).toBe("NEEDS_YOU");
      }

      dbConn.close();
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
