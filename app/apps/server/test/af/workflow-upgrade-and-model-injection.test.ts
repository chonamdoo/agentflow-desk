import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project, Settings } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { startAfPmCard } from "../../src/af/pm-af";
import { resolveStartProvider } from "../../src/af/presets";
import { ProjectionDb } from "../../src/af/projection-db";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import { AF_ROUTES, type AfCall, type AfResult } from "../../src/af/routes-table";
import { type RunningServer, startServer } from "../../src/server";
import { SettingsStore } from "../../src/settings-store";

const TOKEN = "b".repeat(64);
const AUTH_HEADERS = {
  authorization: `Bearer ${TOKEN}`,
  "content-type": "application/json",
};

const VALID_FAST_FIX_YAML = [
  "id: fast-fix",
  "version: 1",
  "kind: graph",
  "entry: work",
  "nodes:",
  "  work: {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md}",
  "  done: {kind: done, disposition: pr}",
  "routes:",
  "  work: {exited: done}",
  "",
].join("\n");

const tempDirs: string[] = [];

function createTempDir(prefix = "af-e2e-upgrade-"): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function createDeferred(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function applyKitBoard(
  db: ProjectionDb,
  projectDir: string,
  capabilities: readonly string[],
): void {
  const upgraded = capabilities.includes("afdesk/5");
  db.applySnapshot({
    schema: "af-board/1",
    state_root: "/var/af/state",
    projects: [
      {
        id: "p1",
        path: projectDir,
        kit: {
          version: upgraded ? "2.0.0-alpha.5" : "2.0.0-alpha.2",
          digest: upgraded ? "sha256-upgraded" : "sha256-legacy",
          capabilities: [...capabilities],
          differs_from_machine: !upgraded,
        },
        board: { cards: [], runs: [] },
      },
    ],
  });
}

function makeProjectRecord(projectDir: string): Project {
  return {
    id: "p1",
    name: "AF Project",
    path: projectDir,
    kind: "local",
    defaultProvider: "claude",
    autonomy: "auto",
    archivedAt: null,
    createdAt: "2026-01-01T00:00:00.000Z",
    updatedAt: "2026-01-01T00:00:00.000Z",
  } as unknown as Project;
}

function makeStartResponder(calls: AfCall[], db: ProjectionDb) {
  return async (call: AfCall): Promise<AfResult> => {
    calls.push(call);
    if (call.argv[0] === "status" && call.argv.includes("--board")) {
      return {
        code: 0,
        stdout: JSON.stringify(projectionSnapshot(db, () => {})),
        stderr: "",
        timedOut: false,
      };
    }
    if (call.argv.includes("--watch")) {
      return new Promise(() => {});
    }
    if (call.argv[0] === "host" && call.argv[1] === "id") {
      return { code: 0, stdout: "host-e2e-1\n", stderr: "", timedOut: false };
    }
    if (call.argv[0] === "doctor") {
      return {
        code: 0,
        stdout: JSON.stringify({ doctor: { scope: { containment: "landlock" } } }),
        stderr: "",
        timedOut: false,
      };
    }
    if (call.argv[0] === "start") {
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-1";
      const line = JSON.stringify({ requested: reqId, origin, run: "run-e2e-1" });
      call.onLine?.(line);
      return { code: 0, stdout: `${line}\n`, stderr: "", timedOut: false };
    }
    return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
  };
}

async function apiJson(
  url: string,
  path: string,
  init: RequestInit = {},
): Promise<{ status: number; body: unknown }> {
  const headers = new Headers(init.headers);
  headers.set("authorization", `Bearer ${TOKEN}`);
  if (init.body && !headers.has("content-type")) {
    headers.set("content-type", "application/json");
  }
  const res = await fetch(`${url}${path}`, { ...init, headers });
  const body = (await res.json().catch(() => null)) as unknown;
  return { status: res.status, body };
}

function assertFlagSequence(
  argv: readonly string[],
  expectedFlags: ReadonlyArray<readonly [string, string?]>,
): void {
  for (const [flag, value] of expectedFlags) {
    const idx = argv.indexOf(flag);
    expect(idx).toBeGreaterThan(-1);
    if (value !== undefined) {
      expect(argv[idx + 1]).toBe(value);
    }
  }
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("AF engine upgrade and workflow model injection integration", () => {
  it("upgrades project kit via POST /api/af/install, awaits projection refresh, and clears afdesk/5 gate", async () => {
    const root = createTempDir("af-e2e-kit-");
    const dataDir = join(root, "data");
    const projectDir = join(root, "repo");
    mkdirSync(dataDir, { recursive: true });
    mkdirSync(projectDir, { recursive: true });

    const db = new ProjectionDb(join(root, "projection.db"));
    let currentCapabilities = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"];
    applyKitBoard(db, projectDir, currentCapabilities);

    const refreshGate = createDeferred();
    let refreshBlocked = false;
    const calls: AfCall[] = [];

    const server: RunningServer = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      projectionDb: db,
      testMode: true,
      afInvoker: async (call) => {
        calls.push(call);
        if (call.argv[0] === "install") {
          currentCapabilities = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"];
          refreshBlocked = true;
          return { code: 0, stdout: "installed\n", stderr: "", timedOut: false };
        }
        if (call.argv[0] === "status" && call.argv.includes("--board")) {
          if (refreshBlocked) {
            await refreshGate.promise;
          }
          applyKitBoard(db, projectDir, currentCapabilities);
          return {
            code: 0,
            stdout: JSON.stringify(projectionSnapshot(db, () => {})),
            stderr: "",
            timedOut: false,
          };
        }
        if (call.argv.includes("--watch")) return new Promise(() => {});
        if (call.argv[0] === "host" && call.argv[1] === "id") {
          return { code: 0, stdout: "host-kit-1\n", stderr: "", timedOut: false };
        }
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      },
    });

    try {
      await vi.waitFor(() => expect(server.getProjectionSnapshot?.()).not.toBeNull());

      const beforeRes = await apiJson(server.url, "/api/af/compositions?project=p1");
      expect(beforeRes.status).toBe(200);
      expect(beforeRes.body).toMatchObject({
        project: "p1",
        kit: {
          supportsCustomWorkflows: false,
          capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"],
        },
      });

      let settled = false;
      const installPromise = fetch(`${server.url}/api/af/install`, {
        method: "POST",
        headers: AUTH_HEADERS,
        body: JSON.stringify({ project: "p1" }),
      }).then((res) => {
        settled = true;
        return res;
      });

      await vi.waitFor(() => expect(refreshBlocked).toBe(true));
      await Promise.resolve();
      expect(settled).toBe(false);

      refreshGate.resolve();
      const installRes = await installPromise;
      expect(installRes.status).toBe(200);

      const installCall = calls.find((c) => c.argv[0] === "install");
      expect(installCall).toMatchObject({
        argv: ["install", "--root", projectDir],
        cwd: projectDir,
        kind: "write",
        human: true,
      });

      const afterRes = await apiJson(server.url, "/api/af/compositions?project=p1");
      expect(afterRes.status).toBe(200);
      const afterBody = afterRes.body as {
        kit: {
          supportsCustomWorkflows: boolean;
          capabilities: string[];
          differsFromMachine: boolean | null;
        };
      };
      expect(afterBody.kit.supportsCustomWorkflows).toBe(true);
      expect(afterBody.kit.capabilities).toContain("afdesk/5");
      expect(afterBody.kit.differsFromMachine).toBe(false);
    } finally {
      refreshGate.resolve();
      await server.close();
      db.close();
    }
  });

  it("injects per-workflow, uniform, manual override, and virtual default guard across AF_ROUTES.start, startAfPmCard, and settings.af.workflowDefaults", async () => {
    const root = createTempDir("af-e2e-model-");
    const dataDir = join(root, "data");
    const projectDir = join(root, "repo");
    const compDir = join(projectDir, ".agent-flow", "compositions");
    mkdirSync(dataDir, { recursive: true });
    mkdirSync(compDir, { recursive: true });
    writeFileSync(join(compDir, "fast-fix.yaml"), VALID_FAST_FIX_YAML, "utf8");

    const db = new ProjectionDb(join(root, "projection.db"));
    applyKitBoard(db, projectDir, ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"]);

    const calls: AfCall[] = [];
    const invoker = makeStartResponder(calls, db);
    const server: RunningServer = await startServer({
      port: 0,
      dataDir,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      projectionDb: db,
      testMode: true,
      afInvoker: invoker,
    });

    const project = makeProjectRecord(projectDir);
    const afProject = { id: "p1", path: projectDir, kit: null };
    const allowPmStart = () => ({
      ok: true as const,
      provenance: "user" as const,
      userTurnId: "u-1",
      turnNo: 1,
    });

    try {
      await vi.waitFor(() => expect(server.getProjectionSnapshot?.()).not.toBeNull());

      const case1Settings = await apiJson(server.url, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({
          af: {
            workflowDefaults: {
              "core-stage1": { provider: "claude", model: "opus-5.5", effort: "high" },
              bugfix: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
            },
          },
        }),
      });
      expect(case1Settings.status).toBe(200);

      calls.length = 0;
      await startAfPmCard({
        projectionDb: db,
        afInvoker: invoker,
        afHostId: async () => "host-e2e-1",
        homeDir: dataDir,
        canPmStartCard: allowPmStart,
        afProject,
        project,
        sessionId: "pm-1",
        input: {
          prompt: "Implement stage 1",
          purpose: "Stage 1",
          card: "c-stage1",
          request_id: "req-stage1",
          composition: "core-stage1",
        },
      });
      const stage1Argv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      expect(stage1Argv).toEqual([
        "start",
        "--request-id",
        "req-stage1",
        "--origin",
        "card:c-stage1",
        "--host",
        "host-e2e-1",
        "--title",
        "Stage 1",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "--model",
        "worker=opus-5.5",
        "--effort",
        "worker=high",
        "--managed",
        "Implement stage 1",
      ]);

      calls.length = 0;
      await startAfPmCard({
        projectionDb: db,
        afInvoker: invoker,
        afHostId: async () => "host-e2e-1",
        homeDir: dataDir,
        canPmStartCard: allowPmStart,
        afProject,
        project,
        sessionId: "pm-1",
        input: {
          prompt: "Fix bug",
          purpose: "Bugfix",
          card: "c-bugfix",
          request_id: "req-bugfix",
          composition: "bugfix",
        },
      });
      const bugfixArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      expect(bugfixArgv).toEqual([
        "start",
        "--request-id",
        "req-bugfix",
        "--origin",
        "card:c-bugfix",
        "--host",
        "host-e2e-1",
        "--title",
        "Bugfix",
        "--provider",
        "codex",
        "--composition",
        "bugfix",
        "--model",
        "worker=gpt-6.1-sol",
        "--effort",
        "worker=medium",
        "--managed",
        "Fix bug",
      ]);

      calls.length = 0;
      await startAfPmCard({
        projectionDb: db,
        afInvoker: invoker,
        afHostId: async () => "host-e2e-1",
        homeDir: dataDir,
        canPmStartCard: allowPmStart,
        afProject,
        project,
        sessionId: "pm-1",
        input: {
          prompt: "Refactor module",
          purpose: "Refactor",
          card: "c-refactor-pm",
          request_id: "req-refactor-pm",
          composition: "refactor",
        },
      });
      const refactorPmArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      expect(refactorPmArgv).toEqual([
        "start",
        "--request-id",
        "req-refactor-pm",
        "--origin",
        "card:c-refactor-pm",
        "--host",
        "host-e2e-1",
        "--title",
        "Refactor",
        "--provider",
        "claude",
        "--composition",
        "refactor",
        "Refactor module",
      ]);
      expect(refactorPmArgv).not.toContain("--model");
      expect(refactorPmArgv).not.toContain("--effort");

      calls.length = 0;
      const refactorRouteRes = await apiJson(server.url, "/api/af/start", {
        method: "POST",
        body: JSON.stringify({
          project: "p1",
          card: "c-refactor-http",
          request_id: "11111111-1111-4111-8111-111111111111",
          title: "Refactor HTTP",
          provider: "claude",
          composition: "refactor",
          managed: true,
          task: "Refactor via route",
        }),
      });
      expect(refactorRouteRes.status).toBe(200);
      const refactorRouteArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      assertFlagSequence(refactorRouteArgv, [
        ["--composition", "refactor"],
        ["--provider", "claude"],
        ["--managed"],
      ]);
      expect(refactorRouteArgv).not.toContain("--model");
      expect(refactorRouteArgv).not.toContain("--effort");

      const uniformDefault = { provider: "codex", model: "gpt-6.1-sol", effort: "xhigh" } as const;
      const uniformPatch = await apiJson(server.url, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({
          af: {
            workflowDefaults: {
              "core-stage1": uniformDefault,
              bugfix: uniformDefault,
              refactor: uniformDefault,
              ".agent-flow/compositions/fast-fix.yaml": uniformDefault,
            },
          },
        }),
      });
      expect(uniformPatch.status).toBe(200);

      for (const [idx, composition] of [
        "core-stage1",
        "bugfix",
        "refactor",
        ".agent-flow/compositions/fast-fix.yaml",
      ].entries()) {
        calls.length = 0;
        await startAfPmCard({
          projectionDb: db,
          afInvoker: invoker,
          afHostId: async () => "host-e2e-1",
          homeDir: dataDir,
          canPmStartCard: allowPmStart,
          afProject,
          project,
          sessionId: "pm-1",
          input: {
            prompt: `Run ${composition}`,
            purpose: `Uniform ${idx}`,
            card: `c-uni-${idx}`,
            request_id: `req-uni-${idx}`,
            composition,
          },
        });
        const pmUniformArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
        expect(pmUniformArgv).toEqual([
          "start",
          "--request-id",
          `req-uni-${idx}`,
          "--origin",
          `card:c-uni-${idx}`,
          "--host",
          "host-e2e-1",
          "--title",
          `Uniform ${idx}`,
          "--provider",
          "codex",
          "--composition",
          composition,
          "--model",
          "worker=gpt-6.1-sol",
          "--effort",
          "worker=xhigh",
          "--managed",
          `Run ${composition}`,
        ]);

        calls.length = 0;
        const routeUniformRes = await apiJson(server.url, "/api/af/start", {
          method: "POST",
          body: JSON.stringify({
            project: "p1",
            card: `c-http-uni-${idx}`,
            request_id: `22222222-2222-4222-8222-22222222220${idx}`,
            title: `HTTP Uniform ${idx}`,
            provider: "codex",
            composition,
            managed: true,
            model: "worker=gpt-6.1-sol",
            effort: "worker=xhigh",
            task: `HTTP Run ${composition}`,
          }),
        });
        expect(routeUniformRes.status).toBe(200);
        const httpUniformArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
        expect(httpUniformArgv).toEqual([
          "start",
          "--request-id",
          `22222222-2222-4222-8222-22222222220${idx}`,
          "--origin",
          `card:c-http-uni-${idx}`,
          "--host",
          "host-e2e-1",
          "--title",
          `HTTP Uniform ${idx}`,
          "--provider",
          "codex",
          "--composition",
          composition,
          "--model",
          "worker=gpt-6.1-sol",
          "--effort",
          "worker=xhigh",
          "--managed",
          `HTTP Run ${composition}`,
        ]);
      }

      await apiJson(server.url, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({
          af: {
            workflowDefaults: {
              "core-stage1": { provider: "claude", model: "opus-5.5", effort: "high" },
            },
          },
        }),
      });

      calls.length = 0;
      const overrideRes = await apiJson(server.url, "/api/af/start", {
        method: "POST",
        body: JSON.stringify({
          project: "p1",
          card: "c-override",
          request_id: "33333333-3333-4333-8333-333333333333",
          title: "Manual Override",
          provider: "codex",
          composition: "core-stage1",
          managed: true,
          model: "worker=gpt-6-astra",
          effort: "worker=low",
          task: "Override default",
        }),
      });
      expect(overrideRes.status).toBe(200);
      const overrideArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      assertFlagSequence(overrideArgv, [
        ["--provider", "codex"],
        ["--composition", "core-stage1"],
        ["--model", "worker=gpt-6-astra"],
        ["--effort", "worker=low"],
        ["--managed"],
      ]);
      expect(overrideArgv).not.toContain("claude");
      expect(overrideArgv).not.toContain("worker=opus-5.5");

      calls.length = 0;
      await startAfPmCard({
        projectionDb: db,
        afInvoker: invoker,
        afHostId: async () => "host-e2e-1",
        homeDir: dataDir,
        canPmStartCard: allowPmStart,
        afProject,
        project,
        sessionId: "pm-1",
        input: {
          prompt: "Explicit provider override",
          purpose: "PM Override",
          card: "c-pm-override",
          request_id: "req-pm-override",
          provider: "codex",
          composition: "core-stage1",
        },
      });
      const pmOverrideArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      expect(pmOverrideArgv).toContain("codex");
      expect(pmOverrideArgv).not.toContain("worker=opus-5.5");
      expect(pmOverrideArgv).not.toContain("--model");

      const virtualDefaultPatch = await apiJson(server.url, "/api/settings", {
        method: "PATCH",
        body: JSON.stringify({
          af: {
            workflowDefaults: {
              "core-stage1": { provider: "claude", model: "default", effort: "high" },
              bugfix: { provider: "codex", model: "  DEFAULT  ", effort: "medium" },
            },
          },
        }),
      });
      expect(virtualDefaultPatch.status).toBe(200);
      expect((virtualDefaultPatch.body as Settings).af.workflowDefaults["core-stage1"]).toEqual({
        provider: "claude",
        model: null,
        effort: null,
      });
      expect((virtualDefaultPatch.body as Settings).af.workflowDefaults.bugfix).toEqual({
        provider: "codex",
        model: null,
        effort: null,
      });
      const persistedSettings = SettingsStore.read(join(dataDir, "settings.json"));
      expect(persistedSettings.af.workflowDefaults["core-stage1"]?.model).toBeNull();
      expect(persistedSettings.af.workflowDefaults.bugfix?.model).toBeNull();
      const rawDisk = JSON.parse(readFileSync(join(dataDir, "settings.json"), "utf8")) as {
        af: { workflowDefaults: Record<string, unknown> };
      };
      expect(rawDisk.af.workflowDefaults["core-stage1"]).toEqual({
        provider: "claude",
        model: null,
        effort: null,
      });
      expect(rawDisk.af.workflowDefaults.bugfix).toEqual({
        provider: "codex",
        model: null,
        effort: null,
      });
      expect(JSON.stringify(rawDisk.af.workflowDefaults)).not.toMatch(/"default"/i);

      calls.length = 0;
      await startAfPmCard({
        projectionDb: db,
        afInvoker: invoker,
        afHostId: async () => "host-e2e-1",
        homeDir: dataDir,
        settings: {
          af: {
            attach: persistedSettings.af.attach,
            progress: persistedSettings.af.progress,
            workflowDefaults: {
              "core-stage1": { provider: "claude", model: "default", effort: "high" },
              bugfix: { provider: "codex", model: "DEFAULT", effort: "medium" },
            },
          },
        },
        canPmStartCard: allowPmStart,
        afProject,
        project,
        sessionId: "pm-1",
        input: {
          prompt: "Guard virtual default in PM",
          purpose: "Guard PM",
          card: "c-pm-default",
          request_id: "req-pm-default",
          composition: "core-stage1",
        },
      });
      const pmDefaultArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
      expect(pmDefaultArgv).not.toContain("--model");
      expect(pmDefaultArgv).not.toContain("--effort");
      expect(pmDefaultArgv).not.toContain("worker=default");

      for (const [idx, modelSpec] of [
        "default",
        "DEFAULT",
        "worker=default",
        "worker=DEFAULT",
        " worker = default ",
      ].entries()) {
        calls.length = 0;
        const routeRes = await apiJson(server.url, "/api/af/start", {
          method: "POST",
          body: JSON.stringify({
            project: "p1",
            card: `c-def-${idx}`,
            request_id: `44444444-4444-4444-8444-44444444440${idx}`,
            title: `Guard route ${idx}`,
            provider: "claude",
            composition: "core-stage1",
            managed: true,
            model: modelSpec,
            effort: "worker=high",
            task: "Guard virtual default",
          }),
        });
        expect(routeRes.status).toBe(200);
        const routeArgv = calls.find((c) => c.argv[0] === "start")?.argv ?? [];
        expect(routeArgv).not.toContain("--model");
        expect(routeArgv).not.toContain("--effort");
        expect(routeArgv).not.toContain("worker=default");
        expect(routeArgv).not.toContain("worker=DEFAULT");
      }

      const directCall = await AF_ROUTES.start.buildCall(
        AF_ROUTES.start.schema.parse({
          project: "p1",
          card: "c-mixed",
          title: "Mixed roles",
          provider: "claude",
          composition: "core-stage1",
          managed: true,
          model: ["worker=default", "reviewer=opus"],
          effort: ["worker=high", "reviewer=medium"],
          task: "Keep non-default role only",
        }),
        {
          cwd: projectDir,
          homeDir: dataDir,
          getHostId: async () => "host-e2e-1",
          resolveStartTarget: () => ({ requestId: "req-mixed", origin: "card:c-mixed" }),
          readRunActions: async () => [],
        },
      );
      expect(directCall.argv).toContain("reviewer=opus");
      expect(directCall.argv).toContain("reviewer=medium");
      expect(directCall.argv).not.toContain("worker=default");
      expect(directCall.argv).not.toContain("worker=high");

      const presetHome = createTempDir("af-e2e-preset-");
      writeFileSync(
        join(presetHome, "presets.json"),
        JSON.stringify({
          "virtual-def": {
            provider: "claude",
            model: " DEFAULT ",
            effort: "high",
          },
        }),
      );
      const presetResolved = resolveStartProvider("virtual-def", presetHome);
      expect(presetResolved.provider).toBe("claude");
      expect(presetResolved.execArgs).not.toContain("--model");
      expect(presetResolved.execArgs).not.toContain("default");
      expect(presetResolved.execArgs).not.toContain("DEFAULT");
    } finally {
      await server.close();
      db.close();
    }
  });
});
