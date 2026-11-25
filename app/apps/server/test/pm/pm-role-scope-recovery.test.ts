import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Project } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { resolveAfRoleScope } from "../../src/af/pm-af";
import type { ProjectionDb } from "../../src/af/projection-db";
import type { AfCall, AfInvokerLike } from "../../src/af/routes-table";
import {
  AfToolsError,
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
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

describe("resolveAfRoleScope automatic af scope init recovery", () => {
  const harnesses: AfPmHarness[] = [];
  const tempDirs: string[] = [];
  const prevLoginShell = isLoginShellPathApplied();

  afterEach(async () => {
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await removeTree(dir);
    }
    if (prevLoginShell) markLoginShellPathApplied();
    else resetLoginShellPathApplied();
  });

  function createFixture() {
    markLoginShellPathApplied();
    const root = mkdtempSync(join(tmpdir(), "pm-role-scope-recovery-"));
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
    return { root, stateRoot, repo, afPath };
  }

  it("invokes af scope init for orchestrator when scope.json is missing", async () => {
    const { stateRoot, repo, afPath } = createFixture();
    const calls: AfCall[] = [];
    const afInvoker: AfInvokerLike = async (call) => {
      calls.push(call);
      writeFileSync(join(stateRoot, "scope.json"), JSON.stringify({ schema: 1 }));
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    };

    const scope = await resolveAfRoleScope({
      role: "orchestrator",
      projectId: null,
      projects: { get: () => makeProject("p1", repo) },
      projectionDb: makeProjectionDb([]),
      resolveAfStateRoot: async () => stateRoot,
      afInvoker,
    });

    expect(calls).toEqual([
      {
        argv: ["scope", "init"],
        cwd: stateRoot,
        kind: "write",
        human: false,
      },
    ]);
    expect(existsSync(join(stateRoot, "scope.json"))).toBe(true);
    expect(scope).toMatchObject({
      role: "orchestrator",
      project: "global",
      afPath,
    });
  });

  it("invokes af scope init for pm when scope.json is missing and skips when scope.json exists", async () => {
    const { stateRoot, repo, afPath } = createFixture();
    const calls: AfCall[] = [];
    const afInvoker: AfInvokerLike = {
      resolveStateRoot: async () => stateRoot,
      af: async (call) => {
        calls.push(call);
        writeFileSync(join(stateRoot, "scope.json"), JSON.stringify({ schema: 1 }));
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      },
    };
    const projectionDb = makeProjectionDb([{ id: "af_proj_1", path: repo }]);
    const projects = { get: () => makeProject("p1", repo) };

    const first = await resolveAfRoleScope({
      role: "pm",
      projectId: "p1",
      projects,
      projectionDb,
      resolveAfStateRoot: async () => stateRoot,
      afInvoker,
    });
    expect(first).toMatchObject({ role: "pm", project: "af_proj_1", afPath });
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual({
      argv: ["scope", "init"],
      cwd: stateRoot,
      kind: "write",
      human: false,
    });

    const second = await resolveAfRoleScope({
      role: "pm",
      projectId: "p1",
      projects,
      projectionDb,
      resolveAfStateRoot: async () => stateRoot,
      afInvoker,
    });
    expect(second).toMatchObject({ role: "pm", project: "af_proj_1", afPath });
    expect(calls).toHaveLength(1);
  });

  it("preserves existing behavior without afInvoker when scope.json is missing", async () => {
    const { stateRoot, repo, afPath } = createFixture();

    const scope = await resolveAfRoleScope({
      role: "orchestrator",
      projectId: null,
      projects: { get: () => makeProject("p1", repo) },
      projectionDb: makeProjectionDb([]),
      resolveAfStateRoot: async () => stateRoot,
    });

    expect(existsSync(join(stateRoot, "scope.json"))).toBe(false);
    expect(scope).toMatchObject({
      role: "orchestrator",
      project: "global",
      afPath,
    });
  });

  it("fails cleanly with AfToolsError when af scope init exits non-zero or times out", async () => {
    const { stateRoot, repo } = createFixture();

    await expect(
      resolveAfRoleScope({
        role: "orchestrator",
        projectId: null,
        projects: { get: () => makeProject("p1", repo) },
        projectionDb: makeProjectionDb([]),
        resolveAfStateRoot: async () => stateRoot,
        afInvoker: async () => ({
          code: 78,
          stdout: "",
          stderr: "af: no_scope: cgroup v2 delegation unavailable\n",
          timedOut: false,
        }),
      }),
    ).rejects.toMatchObject({
      name: "AfToolsError",
      code: "no_scope",
      exitCode: 78,
      message: expect.stringContaining("cgroup v2 delegation unavailable"),
    });

    await expect(
      resolveAfRoleScope({
        role: "orchestrator",
        projectId: null,
        projects: { get: () => makeProject("p1", repo) },
        projectionDb: makeProjectionDb([]),
        resolveAfStateRoot: async () => stateRoot,
        afInvoker: async () => ({
          code: 1,
          stdout: "",
          stderr: "permission denied",
          timedOut: false,
        }),
      }),
    ).rejects.toMatchObject({
      name: "AfToolsError",
      code: "no_scope",
      message: "permission denied",
    });

    await expect(
      resolveAfRoleScope({
        role: "orchestrator",
        projectId: null,
        projects: { get: () => makeProject("p1", repo) },
        projectionDb: makeProjectionDb([]),
        resolveAfStateRoot: async () => stateRoot,
        afInvoker: async () => ({
          code: 0,
          stdout: "",
          stderr: "",
          timedOut: true,
        }),
      }),
    ).rejects.toMatchObject({
      name: "AfToolsError",
      code: "no_scope",
      message: "af scope init timed out",
    });
  });

  it("does not invoke af scope init before login_shell_path_required fails and tolerates tools_lock_missing", async () => {
    const { stateRoot, repo } = createFixture();
    const calls: AfCall[] = [];
    resetLoginShellPathApplied();

    await expect(
      resolveAfRoleScope({
        role: "orchestrator",
        projectId: null,
        projects: { get: () => makeProject("p1", repo) },
        projectionDb: makeProjectionDb([]),
        resolveAfStateRoot: async () => stateRoot,
        afInvoker: async (call) => {
          calls.push(call);
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
      }),
    ).rejects.toMatchObject({ code: "login_shell_path_required" });
    expect(calls).toHaveLength(0);

    markLoginShellPathApplied();
    const scope = await resolveAfRoleScope({
      role: "pm",
      projectId: "p1",
      projects: { get: () => makeProject("p1", repo) },
      projectionDb: makeProjectionDb([{ id: "af_proj_1", path: repo }]),
      resolveAfStateRoot: async () => stateRoot,
      afInvoker: async () => {
        throw new AfToolsError("tools_lock_missing", "missing", "hint");
      },
    });
    expect(scope).toMatchObject({ role: "pm", project: "af_proj_1" });
  });

  it("wires afInvoker through container.ts so RoleSessions initializes missing scope.json once", async () => {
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
        writeFileSync(join(h.stateRoot, "scope.json"), JSON.stringify({ schema: 1 }));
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
    expect(existsSync(join(h.stateRoot, "scope.json"))).toBe(true);
    expect(scopeInitCalls).toEqual([
      {
        argv: ["scope", "init"],
        cwd: h.stateRoot,
        kind: "write",
        human: false,
      },
    ]);

    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    expect(pm.afScope).toMatchObject({
      role: "pm",
      project: h.afProjectId,
      afPath,
    });
    expect(scopeInitCalls).toHaveLength(1);
  });
});
