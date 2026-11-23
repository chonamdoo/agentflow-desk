import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { buildAfState } from "../../src/af/af-state";
import { createContainmentReader } from "../../src/af/containment";
import { ProjectionDb } from "../../src/af/projection-db";
import { AF_PM_ROUTES, AF_ROUTES, type AfCall } from "../../src/af/routes-table";
import { afRoutes } from "../../src/routes/af";

const dirs: string[] = [];

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M3 C22 hold-global route and unregistered scopes projection", () => {
  it("routes hold-global to af hold --global --<mode> with human:true, 600s timeout, and home cwd", async () => {
    const calls: AfCall[] = [];
    const homeDir = mkdtempSync(join(tmpdir(), "af-c22-home-"));
    dirs.push(homeDir);

    const app = afRoutes({
      af: async (call) => {
        calls.push(call);
        return { code: 0, stdout: JSON.stringify({ ok: true }), stderr: "", timedOut: false };
      },
      projection: {
        isReady: () => true,
        getProjects: async () => [],
        getRun: async () => null,
      },
      homeDir,
    });

    for (const [mode, flag] of [
      ["pause", "--pause"],
      ["cancel", "--cancel"],
      ["clear", "--clear"],
    ] as const) {
      const res = await app.request("/af/hold-global", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ mode }),
      });
      expect(res.status).toBe(200);
      const last = calls.at(-1);
      expect(last).toMatchObject({
        argv: ["hold", "--global", flag],
        cwd: homeDir,
        kind: "write",
        human: true,
        timeoutMs: 600_000,
      });
    }

    const badMode = await app.request("/af/hold-global", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ mode: "destroy" }),
    });
    expect(badMode.status).toBe(400);

    const extraKey = await app.request("/af/hold-global", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ mode: "pause", project: "p1" }),
    });
    expect(extraKey.status).toBe(400);

    expect("hold-global" in AF_ROUTES).toBe(true);
    expect("hold-global" in AF_PM_ROUTES).toBe(false);
  });

  it("passes through exit code 4 on partial global hold convergence", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "af-c22-partial-"));
    dirs.push(homeDir);
    const app = afRoutes({
      af: async () => ({
        code: 4,
        stdout: JSON.stringify({ accepted: true, pending: ["repo-locked"] }),
        stderr: "",
        timedOut: false,
      }),
      projection: {
        isReady: () => true,
        getProjects: async () => [],
        getRun: async () => null,
      },
      homeDir,
    });

    const res = await app.request("/af/hold-global", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ mode: "pause" }),
    });
    expect(res.status).toBe(200);
    const body = (await res.json()) as { code: number };
    expect(body.code).toBe(4);
  });

  it("surfaces global hold and unregistered_scopes from global_json in buildAfState", () => {
    const dir = mkdtempSync(join(tmpdir(), "af-c22-state-"));
    dirs.push(dir);
    const db = new ProjectionDb(join(dir, "projection.db"));
    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: dir,
        global: {
          hold: { gen: 2, mode: "pause", scope: "global", drained: true },
          unregistered_scopes: [
            {
              leaf: "run-orphan-1",
              project: "unreg-repo",
              path: "/tmp/unreg-repo",
              run: "run-orphan-1",
              members: 2,
              supervisor_alive: true,
            },
          ],
        },
        projects: [],
      });

      const state = buildAfState(db, dir, undefined, undefined, {
        containment: "landlock",
        unregistered_scopes: [
          {
            leaf: "run-orphan-1",
            project: "unreg-repo",
            path: "/tmp/unreg-repo",
            run: "run-orphan-1",
            members: 2,
            supervisor_alive: true,
          },
          {
            leaf: "run-doctor-2",
            project: "doctor-repo",
            path: "/tmp/doctor-repo",
            run: "run-doctor-2",
            members: 1,
            supervisor_alive: true,
          },
        ],
      });
      expect(state.hold).toEqual({ gen: 2, mode: "pause", scope: "global", drained: true });
      expect(state.unregistered_scopes).toEqual([
        {
          leaf: "run-orphan-1",
          project: "unreg-repo",
          path: "/tmp/unreg-repo",
          run: "run-orphan-1",
          members: 2,
          supervisor_alive: true,
        },
        {
          leaf: "run-doctor-2",
          project: "doctor-repo",
          path: "/tmp/doctor-repo",
          run: "run-doctor-2",
          members: 1,
          supervisor_alive: true,
        },
      ]);
    } finally {
      db.close();
    }
  });

  it("extracts unregistered_scopes from af doctor via createContainmentReader", async () => {
    const dir = mkdtempSync(join(tmpdir(), "af-c22-doctor-"));
    dirs.push(dir);
    const repoDir = join(dir, "repo-1");
    mkdirSync(repoDir, { recursive: true });
    const db = new ProjectionDb(join(dir, "projection.db"));
    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: dir,
        projects: [
          {
            id: "proj-1",
            path: repoDir,
            board: { schema: "af-board/1", cards: [], runs: [] },
          },
        ],
      });

      const reader = createContainmentReader(async () => ({
        code: 0,
        stdout: JSON.stringify({
          doctor: {
            scope: { grade: "A", containment: "landlock", root: "/sys/fs/cgroup/af" },
            recovery: { timer: true },
            unregistered_scopes: [
              {
                leaf: "run-doctor-only",
                project: "outside-repo",
                path: "/tmp/outside-repo",
                run: "run-doctor-only",
                members: 2,
                supervisor_alive: true,
              },
            ],
          },
        }),
        stderr: "",
        timedOut: false,
      }));
      await reader.refresh(db);

      const diag = reader.diagnostics();
      expect(diag?.unregistered_scopes).toEqual([
        {
          leaf: "run-doctor-only",
          project: "outside-repo",
          path: "/tmp/outside-repo",
          run: "run-doctor-only",
          members: 2,
          supervisor_alive: true,
        },
      ]);

      const state = buildAfState(db, dir, undefined, undefined, diag);
      expect(state.unregistered_scopes).toEqual(diag?.unregistered_scopes);
    } finally {
      db.close();
    }
  });

  it("queries af doctor --all from fallbackCwd with 0 projects and clears unregistered_scopes after invalidate()", async () => {
    const dir = mkdtempSync(join(tmpdir(), "af-c22-doctor-zero-"));
    dirs.push(dir);
    const db = new ProjectionDb(join(dir, "projection.db"));
    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: dir,
        projects: [],
      });

      const doctorCalls: AfCall[] = [];
      let registered = false;
      const reader = createContainmentReader(
        async (call) => {
          doctorCalls.push(call);
          return {
            code: 0,
            stdout: JSON.stringify({
              doctor: {
                scope: { grade: "A", containment: "landlock", root: "/sys/fs/cgroup/af" },
                unregistered_scopes: registered
                  ? []
                  : [
                      {
                        leaf: "run-zero-proj",
                        project: "stray",
                        path: "/tmp/stray",
                        run: "run-zero-proj",
                        members: 1,
                        supervisor_alive: true,
                      },
                    ],
              },
            }),
            stderr: "",
            timedOut: false,
          };
        },
        { fallbackCwd: dir },
      );

      await reader.refresh(db);
      expect(doctorCalls).toHaveLength(1);
      expect(doctorCalls[0]?.argv).toEqual(["doctor", "--all"]);
      expect(doctorCalls[0]?.cwd).toBe(dir);
      expect(reader.diagnostics()?.unregistered_scopes).toHaveLength(1);

      registered = true;
      await reader.refresh(db);
      expect(doctorCalls).toHaveLength(1);

      reader.invalidate();
      await reader.refresh(db);
      expect(doctorCalls).toHaveLength(2);
      expect(reader.diagnostics()?.unregistered_scopes).toBeUndefined();
    } finally {
      db.close();
    }
  });
});
