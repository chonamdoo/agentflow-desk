import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project, RunnerCommandName, RunnerCommandOf } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { resolveAfRoleScope, supportsHostRoleAfScope } from "../../src/af/pm-af";
import type { ProjectionDb } from "../../src/af/projection-db";
import type { AfCall } from "../../src/af/routes-table";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import { McpTokenStore } from "../../src/mcp/tokens";
import type { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { createGithubEnv, type GithubEnv } from "../support/github-env";
import { removeTree } from "../support/remove-tree";
import { type AfPmHarness, startAfPmHarness, writeLockedFakeAf } from "./pm-test-harness";

function sha256(file: string): string {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function makeProject(id: string, path: string): Project {
  return {
    id,
    name: id,
    slug: id,
    path,
    defaultProvider: "claude",
    defaultModel: null,
    defaultEffort: null,
    archivedAt: null,
    createdAt: "2026-01-01T00:00:00.000Z",
    updatedAt: "2026-01-01T00:00:00.000Z",
  } as unknown as Project;
}

function makeProjectionDb(entries: Array<{ id: string; path: string }>): ProjectionDb {
  return {
    isInitialized: () => true,
    getProjects: () => entries,
  } as unknown as ProjectionDb;
}

async function withPlatform<T>(platform: NodeJS.Platform, fn: () => Promise<T> | T): Promise<T> {
  const original = process.platform;
  Object.defineProperty(process, "platform", { value: platform, configurable: true });
  try {
    return await fn();
  } finally {
    Object.defineProperty(process, "platform", { value: original, configurable: true });
  }
}

describe("host role afScope support and non-Linux Grade C/D bypass", () => {
  const harnesses: AfPmHarness[] = [];
  const githubEnvs: GithubEnv[] = [];
  const tempDirs: string[] = [];
  const prevLoginShell = isLoginShellPathApplied();

  afterEach(async () => {
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
    while (githubEnvs.length > 0) {
      await githubEnvs.pop()?.close();
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await removeTree(dir);
    }
    if (prevLoginShell) markLoginShellPathApplied();
    else resetLoginShellPathApplied();
  });

  function createFixture(grade?: string) {
    markLoginShellPathApplied();
    const root = mkdtempSync(join(tmpdir(), "pm-role-scope-grade-"));
    tempDirs.push(root);
    const stateRoot = join(root, "af-state");
    const repo = join(root, "repo");
    mkdirSync(stateRoot, { recursive: true });
    mkdirSync(repo, { recursive: true });
    const { afPath } = writeLockedFakeAf(stateRoot, "#!/bin/sh\nexit 0\n");
    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: afPath, sha256: sha256(afPath), version: "0.1.0" },
        providers: { claude: { path: join(root, "claude"), sha256: "a".repeat(64) } },
      }),
    );
    if (grade !== undefined) {
      writeFileSync(join(stateRoot, "scope.json"), JSON.stringify({ schema: 1, grade }));
    }
    return { root, stateRoot, repo, afPath };
  }

  it("evaluates supportsHostRoleAfScope across darwin/linux and scope grades", () => {
    const missing = createFixture();
    expect(supportsHostRoleAfScope(undefined, "darwin")).toBe(true);
    expect(supportsHostRoleAfScope(missing.stateRoot, "darwin")).toBe(true);
    expect(supportsHostRoleAfScope(missing.stateRoot, "linux")).toBe(true);

    const gradeD = createFixture("D");
    expect(supportsHostRoleAfScope(gradeD.stateRoot, "darwin")).toBe(false);
    expect(supportsHostRoleAfScope(gradeD.stateRoot, "win32")).toBe(false);
    expect(supportsHostRoleAfScope(gradeD.stateRoot, "linux")).toBe(true);

    const gradeC = createFixture("C");
    expect(supportsHostRoleAfScope(gradeC.stateRoot, "darwin")).toBe(false);
    expect(supportsHostRoleAfScope(gradeC.stateRoot, "linux")).toBe(true);

    const gradeA = createFixture("A");
    expect(supportsHostRoleAfScope(gradeA.stateRoot, "darwin")).toBe(true);
    expect(supportsHostRoleAfScope(gradeA.stateRoot, "linux")).toBe(true);

    writeFileSync(join(gradeA.stateRoot, "scope.json"), "{invalid-json");
    expect(supportsHostRoleAfScope(gradeA.stateRoot, "darwin")).toBe(true);
  });

  it("returns undefined from resolveAfRoleScope on non-Linux Grade C/D and keeps Linux Grade D intact", async () => {
    const gradeD = createFixture("D");
    const projects = { get: () => makeProject("p1", gradeD.repo) };
    const projectionDb = makeProjectionDb([{ id: "af_proj_1", path: gradeD.repo }]);

    await expect(
      resolveAfRoleScope({
        role: "orchestrator",
        projectId: null,
        projects,
        projectionDb,
        resolveAfStateRoot: async () => gradeD.stateRoot,
        platform: "darwin",
      }),
    ).resolves.toBeUndefined();

    await expect(
      resolveAfRoleScope({
        role: "pm",
        projectId: "p1",
        projects,
        projectionDb,
        resolveAfStateRoot: async () => gradeD.stateRoot,
        platform: "darwin",
      }),
    ).resolves.toBeUndefined();

    const linuxScope = await resolveAfRoleScope({
      role: "orchestrator",
      projectId: null,
      projects,
      projectionDb,
      resolveAfStateRoot: async () => gradeD.stateRoot,
      platform: "linux",
    });
    expect(linuxScope).toMatchObject({
      role: "orchestrator",
      project: "global",
      afPath: gradeD.afPath,
    });
  });

  it("does not invoke af scope init automatically when scope.json is missing", async () => {
    const h = await startAfPmHarness();
    harnesses.push(h);
    const { afPath } = writeLockedFakeAf(h.stateRoot, "#!/bin/sh\nexit 0\n");
    writeFileSync(
      join(h.stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: afPath, sha256: sha256(afPath), version: "0.1.0" },
        providers: { claude: { path: join(h.home, "claude"), sha256: "a".repeat(64) } },
      }),
    );

    const scopeInitCalls: AfCall[] = [];
    h.setResponder((call) => {
      if (call.argv[0] === "scope" && call.argv[1] === "init") {
        scopeInitCalls.push(call);
      }
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    });

    expect(existsSync(join(h.stateRoot, "scope.json"))).toBe(false);
    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    expect(orchestrator.afScope).toMatchObject({
      role: "orchestrator",
      project: "global",
      afPath,
    });
    expect(scopeInitCalls).toHaveLength(0);
    expect(existsSync(join(h.stateRoot, "scope.json"))).toBe(false);
  });

  it("clears persisted role afScope on non-Linux Grade D in launcher.sessionOptions and launcher.resume while preserving worker afScope", async () => {
    const env = createGithubEnv();
    githubEnvs.push(env);
    const { stateRoot, afPath } = createFixture("D");
    const runnerCalls: Array<RunnerCommandOf<RunnerCommandName>> = [];
    const runner = {
      isConnected: () => true,
      runnerId: () => "runner-grade-d",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: { resume: true, vendorHistory: false },
        },
      ],
      mcpProxyUrl: () => "http://127.0.0.1:4123/mcp",
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        runnerCalls.push(command);
        if (command.name === "session.start") {
          return { resumeToken: `resume-${command.sessionId}` };
        }
        return {};
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    const launcher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
      } as unknown as ProjectService,
      runner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens: new McpTokenStore(env.db.db),
      resolveAfStateRoot: async () => stateRoot,
    });

    const orchestrator = env.addSession({
      role: "orchestrator",
      projectId: null,
      status: "idle",
      provider: "claude",
      afScope: {
        role: "orchestrator",
        project: "global",
        statusFile: join(env.dir, "orch-status.json"),
        afPath,
      },
    });
    const worker = env.addSession({
      role: "agent",
      status: "idle",
      provider: "claude",
      afScope: {
        run: "run-1",
        role: "worker",
        attempt: 0,
        statusFile: join(env.dir, "worker-status.json"),
        afPath,
      },
    });

    await withPlatform("darwin", async () => {
      const orchOpts = launcher.sessionOptions(orchestrator, null, stateRoot);
      expect(orchOpts.afScope).toBeUndefined();
      expect(orchOpts.env?.AGENT_FLOW_STATE_ROOT).toBeUndefined();

      await launcher.resume(orchestrator);
      const startCmd = runnerCalls.find(
        (cmd): cmd is RunnerCommandOf<"session.start"> => cmd.name === "session.start",
      );
      expect(startCmd?.options.afScope).toBeUndefined();
      expect(startCmd?.options.env?.AGENT_FLOW_STATE_ROOT).toBeUndefined();

      const workerOpts = launcher.sessionOptions(worker, null, stateRoot);
      expect(workerOpts.afScope).toMatchObject({
        run: "run-1",
        role: "worker",
        afPath,
      });
      expect(workerOpts.env?.AGENT_FLOW_STATE_ROOT).toBe(stateRoot);
    });

    await withPlatform("linux", () => {
      const orchOpts = launcher.sessionOptions(orchestrator, null, stateRoot);
      expect(orchOpts.afScope).toMatchObject({
        role: "orchestrator",
        project: "global",
        afPath,
      });
    });
  });
});
