import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfConflictTracker } from "../../src/af/conflict";
import { computeAfInboxItems, createAfInboxState } from "../../src/af/inbox";
import {
  type AfBoardAllSnapshot,
  ProjectionDb,
  projectionDbPath,
} from "../../src/af/projection-db";
import { createAfRuntime } from "../../src/af/runtime";
import { openDatabase } from "../../src/db/client";
import { EventStore } from "../../src/events/store";
import { ensureHome } from "../../src/paths";
import { inboxRoutes } from "../../src/routes/inbox";
import { RunnerHub } from "../../src/runner/hub";
import { createServices } from "../../src/services/container";
import type { Exec } from "../../src/services/exec";
import { MemorySecretStore } from "../../src/services/secrets";
import { SettingsStore } from "../../src/settings-store";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M2 C17 worktree conflict inbox items", () => {
  it("conflict item is computed", async () => {
    const home = tempDir("af-conflict-home-");
    const repo = tempDir("af-conflict-repo-");
    const wt1 = join(home, "wt-1");
    const wt2 = join(home, "wt-2");
    const wtDone = join(home, "wt-done");
    mkdirSync(wt1, { recursive: true });
    mkdirSync(wt2, { recursive: true });
    mkdirSync(wtDone, { recursive: true });

    const snapshot: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        {
          id: "proj-1",
          path: repo,
          board: {
            schema: "af-board/1",
            requests: [],
            runs: [
              {
                run: "run-a",
                origin: "card:a",
                request_id: "ra",
                attempt: { task: "t1", n: 1 },
                desired: "live",
                intent_pending: false,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                card_state: "WORKING",
                worktree: wt1,
                base: "base-a",
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
              },
              {
                run: "run-b",
                origin: "card:b",
                request_id: "rb",
                attempt: { task: "t1", n: 1 },
                desired: "live",
                intent_pending: false,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                card_state: "IDLE",
                worktree: wt2,
                base: "base-b",
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
              },
              {
                run: "run-done",
                origin: "card:done",
                request_id: "rd",
                attempt: { task: "t1", n: 1 },
                desired: "done",
                intent_pending: false,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                card_state: "READY_TO_MERGE",
                worktree: wtDone,
                base: "base-d",
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
              },
            ],
            cards: [
              {
                key: "card:a",
                origin: "card:a",
                title: "Task A",
                provider: "claude",
                host: "h1",
                request_id: "ra",
                run: "run-a",
                card_state: "WORKING",
              },
              {
                key: "card:b",
                origin: "card:b",
                title: "Task B",
                provider: "codex",
                host: "h1",
                request_id: "rb",
                run: "run-b",
                card_state: "IDLE",
              },
              {
                key: "card:done",
                origin: "card:done",
                title: "Task Done",
                provider: "claude",
                host: "h1",
                request_id: "rd",
                run: "run-done",
                card_state: "READY_TO_MERGE",
              },
            ],
          },
        },
      ],
    };

    const db = new ProjectionDb(projectionDbPath(home));
    db.applySnapshot(snapshot);

    const gitCalls: Array<{
      cmd: string;
      args: readonly string[];
      cwd: string;
      hasSignal: boolean;
    }> = [];
    let wt2Files = "src/b.ts\n";
    let inFlightGate: Promise<void> | undefined;
    let releaseInFlight: (() => void) | undefined;
    const exec: Exec = async (cmd, args, opts) => {
      const cwd = opts?.cwd ?? "";
      gitCalls.push({ cmd, args, cwd, hasSignal: Boolean(opts?.signal) });
      expect(args.slice(0, 4)).toEqual(["diff", "--no-ext-diff", "--no-textconv", "--name-only"]);
      expect(args.at(-1)).toBe("--");
      if (inFlightGate) await inFlightGate;
      if (cwd === wt1) {
        return {
          code: 0,
          stdout: "src/shared.ts\nsrc/a.ts\n",
          stderr: "",
          notFound: false,
          timedOut: false,
          path: "/usr/bin/git",
        };
      }
      if (cwd === wt2) {
        return {
          code: 0,
          stdout: wt2Files,
          stderr: "",
          notFound: false,
          timedOut: false,
          path: "/usr/bin/git",
        };
      }
      return {
        code: 0,
        stdout: "src/shared.ts\n",
        stderr: "",
        notFound: false,
        timedOut: false,
        path: "/usr/bin/git",
      };
    };

    const tracker = new AfConflictTracker({ db, exec, intervalMs: 15 });
    try {
      expect(await tracker.refresh()).toHaveLength(0);
      expect(gitCalls.every((c) => c.cwd !== wtDone && c.hasSignal)).toBe(true);
      expect(gitCalls).toEqual(
        expect.arrayContaining([
          expect.objectContaining({
            cmd: "git",
            args: ["diff", "--no-ext-diff", "--no-textconv", "--name-only", "base-a..HEAD", "--"],
            cwd: wt1,
          }),
          expect.objectContaining({
            cmd: "git",
            args: ["diff", "--no-ext-diff", "--no-textconv", "--name-only", "base-b..HEAD", "--"],
            cwd: wt2,
          }),
        ]),
      );

      wt2Files = "src/b.ts\nsrc/shared.ts\n";
      tracker.start(15);
      await vi.waitFor(() => expect(tracker.getOverlaps("proj-1")).toHaveLength(1), {
        timeout: 1_000,
      });
      const overlaps = tracker.getOverlaps("proj-1");
      expect(overlaps[0]).toMatchObject({
        project: "proj-1",
        runA: "run-a",
        runB: "run-b",
        files: ["src/shared.ts"],
      });

      const state = createAfInboxState();
      const items = computeAfInboxItems(db, undefined, {
        state,
        now: 1_000,
        conflictTracker: tracker,
      });
      const conflicts = items.filter((item) => item.kind === "conflict");
      expect(conflicts).toHaveLength(1);
      expect(conflicts[0]).toMatchObject({
        id: "af:proj-1:run-a:run-b:conflict",
        kind: "conflict",
        status: "open",
        projectId: "proj-1",
      });
      expect(conflicts[0]?.body).toContain("src/shared.ts");

      inFlightGate = new Promise((resolve) => {
        releaseInFlight = resolve;
      });
      const pendingRefresh = tracker.refresh();
      let stopped = false;
      const stopPromise = tracker.stop().then(() => {
        stopped = true;
      });
      await Promise.resolve();
      expect(stopped).toBe(false);
      releaseInFlight?.();
      await Promise.all([pendingRefresh, stopPromise]);
      inFlightGate = undefined;

      const paths = ensureHome(home);
      const serverDb = openDatabase(":memory:");
      const store = new EventStore(serverDb.db);
      const runners = new RunnerHub({ db: serverDb.db, store, mcpUpstreamUrl: () => "" });
      const services = createServices({
        db: serverDb.db,
        store,
        paths,
        settings: new SettingsStore(paths.settings),
        runner: runners.home(),
        secrets: new MemorySecretStore(),
        projectsDir: join(home, "clones"),
      });
      const runtime = createAfRuntime({
        db,
        invoker: {
          af: async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
          resolveStateRoot: async () => home,
        },
        runner: services.runner,
        tokens: services.mcpTokens,
        launcher: {
          sessionOptions: (s) => ({
            sessionId: s.id,
            role: s.role,
            cwd: s.cwd,
            autonomy: s.autonomy,
            planMode: Boolean(s.planMode),
            mcpServers: [],
            additionalDirectories: [],
            ...(s.afScope ? { afScope: s.afScope } : {}),
          }),
        },
        exec,
        userHome: home,
        localHostId: "h1",
      });
      await runtime.conflictTracker.refresh();
      const api = new Hono().route(
        "/",
        inboxRoutes(services, {
          projectionDb: db,
          computeOptions: { conflictTracker: runtime.conflictTracker },
        }),
      );
      const res = await api.request("/");
      const body = (await res.json()) as Array<{ kind: string; id: string }>;
      expect(
        body.some(
          (item) => item.kind === "conflict" && item.id === "af:proj-1:run-a:run-b:conflict",
        ),
      ).toBe(true);
      await runtime.stop();

      const badRefDb = new ProjectionDb(projectionDbPath(tempDir("af-badref-")));
      const wtBad = tempDir("af-wt-bad-");
      badRefDb.applySnapshot({
        schema: "af-board/1",
        projects: [
          {
            id: "proj-bad",
            path: repo,
            board: {
              schema: "af-board/1",
              requests: [],
              cards: [],
              runs: [
                {
                  run: "r1",
                  origin: "card:b1",
                  request_id: "br1",
                  attempt: { task: "t1", n: 1 },
                  desired: "live",
                  intent_pending: false,
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  card_state: "WORKING",
                  worktree: wt1,
                  base: "--output=/tmp/pwned",
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                },
                {
                  run: "r2",
                  origin: "card:b2",
                  request_id: "br2",
                  attempt: { task: "t1", n: 1 },
                  desired: "live",
                  intent_pending: false,
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  card_state: "WORKING",
                  worktree: wtBad,
                  base: "main..evil",
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                },
              ],
            },
          },
        ],
      });
      const beforeBad = gitCalls.length;
      const badTracker = new AfConflictTracker({ db: badRefDb, exec });
      expect(await badTracker.refresh()).toEqual([]);
      expect(gitCalls).toHaveLength(beforeBad);
      await badTracker.stop();
      badRefDb.close();
      serverDb.close();
    } finally {
      await tracker.stop();
      db.close();
    }
  });
});
