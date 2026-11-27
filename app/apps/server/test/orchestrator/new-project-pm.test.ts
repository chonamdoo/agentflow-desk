import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { RoleSessionResponse, SessionSnapshot } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AfInvokerLike } from "../../src/af/routes-table";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import {
  type Harness,
  startHarness,
  waitForAfProjectionReady,
  waitUntil,
} from "../support/harness";
import { removeTree } from "../support/remove-tree";

const harnesses: Harness[] = [];
const tempDirs: string[] = [];

afterEach(async () => {
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) removeTree(dir);
  }
});

function createGitRepo(dir: string): void {
  mkdirSync(dir, { recursive: true });
  const git = (...args: string[]) => execFileSync("git", ["-C", dir, ...args], { stdio: "pipe" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "test@example.com");
  git("config", "user.name", "Test");
  writeFileSync(join(dir, "README.md"), "# test\n");
  git("add", ".");
  git("commit", "-q", "-m", "init");
}

function createDynamicAfInvoker(
  stateRoot: string,
  newProjectId: string,
): {
  invoker: AfInvokerLike;
  addExternalProject: (id: string, path: string) => void;
} {
  const registeredProjects: Array<{ id: string; path: string }> = [];
  const invoker: AfInvokerLike = {
    resolveStateRoot: async () => stateRoot,
    af: async (call) => {
      if (call.argv[0] === "status" && call.argv.includes("--watch")) {
        return new Promise((resolve) => {
          const done = () => resolve({ code: 0, stdout: "", stderr: "", timedOut: false });
          if (call.signal?.aborted) {
            done();
            return;
          }
          call.signal?.addEventListener("abort", done, { once: true });
        });
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        const board = {
          schema: "af-board/1",
          state_root: stateRoot,
          projects: registeredProjects.map((project) => ({
            id: project.id,
            path: project.path,
            board: { schema: "af-board/1", cards: [], runs: [], requests: [] },
          })),
        };
        return { code: 0, stdout: `${JSON.stringify(board)}\n`, stderr: "", timedOut: false };
      }
      if (call.argv[0] === "project" && call.argv[1] === "add") {
        const path = call.argv[2] ?? "";
        const added = !registeredProjects.some((p) => p.id === newProjectId);
        if (added) {
          registeredProjects.push({ id: newProjectId, path });
        }
        return {
          code: 0,
          stdout: `${JSON.stringify({
            project: { id: newProjectId, path },
            added,
            kit: { action: "installed", version: "0.2.0", capabilities: [] },
          })}\n`,
          stderr: "",
          timedOut: false,
        };
      }
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "test-host\n", stderr: "", timedOut: false };
      }
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    },
  };
  return {
    invoker,
    addExternalProject: (id, path) => {
      if (!registeredProjects.some((p) => p.id === id)) {
        registeredProjects.push({ id, path });
      }
    },
  };
}

describe("new-project PM creation and projection resolution", () => {
  it("handles unmaterialized projected projects, preserves message_pm noSpawn before ensure, and delivers after POST /pm", async () => {
    const prevLoginShellApplied = isLoginShellPathApplied();
    markLoginShellPathApplied();
    try {
      const stateRoot = mkdtempSync(join(tmpdir(), "codeden-af-state-"));
      tempDirs.push(stateRoot);
      const afProjectId = "proj-new-af-1";
      const lateProjectId = "proj-late-af-2";
      const { invoker, addExternalProject } = createDynamicAfInvoker(stateRoot, afProjectId);

      const h = await startHarness({ afInvoker: invoker });
      harnesses.push(h);
      await waitForAfProjectionReady(h.server);

      const repoNew = join(h.home, "repo-new-af");
      createGitRepo(repoNew);
      const repoLate = join(h.home, "repo-late-af");
      createGitRepo(repoLate);

      const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);

      const addRes = await h.api("POST", "/af/project-add", { path: repoNew });
      expect(addRes.status).toBe(200);
      expect(h.server.services.projectionDb.getProjects().map((p) => p.id)).toContain(afProjectId);
      expect(h.server.services.projects.list().some((p) => p.id === afProjectId)).toBe(false);

      const getBeforeRes = await h.api("GET", `/orchestration/projects/${afProjectId}/pm`);
      expect(getBeforeRes.status).toBe(200);
      expect(RoleSessionResponse.parse(getBeforeRes.body).session).toBeNull();

      const ensureSpy = vi.spyOn(h.server.services.orchestration.roles, "ensure");
      const msgBefore = await h.server.services.tools.call(
        "message_pm",
        { projectId: afProjectId, text: "Check before PM exists" },
        {
          role: "orchestrator",
          sessionId: orchestrator.id,
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(msgBefore.isError).toBe(false);
      expect(msgBefore.text).toContain("그 프로젝트의 PM이 없다");
      expect(ensureSpy).not.toHaveBeenCalled();
      expect(h.server.services.orchestration.roles.find("pm", afProjectId)).toBeUndefined();
      ensureSpy.mockRestore();

      const ensurePmRes = await h.api("POST", `/orchestration/projects/${afProjectId}/pm`, {});
      expect(ensurePmRes.status).toBe(200);
      const createdPm = RoleSessionResponse.parse(ensurePmRes.body).session;
      expect(createdPm).not.toBeNull();
      expect(createdPm?.role).toBe("pm");
      expect(createdPm?.projectId).toBe(afProjectId);
      expect(h.server.services.projects.list().some((p) => p.id === afProjectId)).toBe(true);

      if (!createdPm) throw new Error("Expected PM session");
      await waitUntil(async () =>
        (await h.detail(createdPm.id)).session.status === "idle" ? true : undefined,
      );

      const msgAfter = await h.server.services.tools.call(
        "message_pm",
        { projectId: afProjectId, text: "Now run checks on the new project" },
        {
          role: "orchestrator",
          sessionId: orchestrator.id,
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(msgAfter.isError).toBe(false);
      expect(msgAfter.text).not.toContain("그 프로젝트의 PM이 없다");
      expect(msgAfter.text).toContain("Message sent to the PM of repo-new-af");
      const pmSnapshot = await waitUntil(async () => {
        const res = await h.api("GET", `/sessions/${createdPm.id}/snapshot`);
        const snapshot = SessionSnapshot.parse(res.body);
        return snapshot.session.status === "idle" &&
          snapshot.items.some(
            (record) =>
              record.item.kind === "user_message" &&
              record.item.input.text.includes("Now run checks on the new project"),
          )
          ? snapshot
          : undefined;
      });
      expect(pmSnapshot.turns.length).toBeGreaterThanOrEqual(1);

      addExternalProject(lateProjectId, repoLate);
      const lateGetRes = await h.api("GET", `/orchestration/projects/${lateProjectId}/pm`);
      expect(lateGetRes.status).toBe(200);
      expect(RoleSessionResponse.parse(lateGetRes.body).session).toBeNull();

      const missingRes = await h.api("GET", "/orchestration/projects/does-not-exist/pm");
      expect(missingRes.status).toBe(404);

      const msgMissing = await h.server.services.tools.call(
        "message_pm",
        { projectId: "does-not-exist", text: "Hello?" },
        {
          role: "orchestrator",
          sessionId: orchestrator.id,
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(msgMissing.isError).toBe(true);
      expect(msgMissing.text).toContain("No project does-not-exist");
    } finally {
      if (!prevLoginShellApplied) resetLoginShellPathApplied();
    }
  }, 60_000);
});
