import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AfBoardAllSnapshot,
  ProjectionDb,
  projectionDbPath,
} from "../../src/af/projection-db";
import { AfQueueLoop } from "../../src/af/queue-loop";
import type { AfCall, AfResult } from "../../src/af/routes-table";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

function boardWithQueue(
  projectPath: string,
  requests: NonNullable<AfBoardAllSnapshot["projects"][number]["board"]["requests"]>,
  runs: AfBoardAllSnapshot["projects"][number]["board"]["runs"] = [],
  cards: AfBoardAllSnapshot["projects"][number]["board"]["cards"] = [],
): AfBoardAllSnapshot {
  return {
    schema: "af-board/1",
    projects: [
      {
        id: "proj-1",
        path: projectPath,
        board: {
          schema: "af-board/1",
          requests,
          runs,
          cards,
        },
      },
    ],
  };
}

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M2 C17 AfQueueLoop and conflict detection", () => {
  it("queue loop starts when slot frees", async () => {
    const home = tempDir("af-queue-free-");
    const repo = tempDir("af-queue-repo-");
    const db = new ProjectionDb(projectionDbPath(home));
    db.applySnapshot(
      boardWithQueue(repo, [
        {
          request_id: "11111111-1111-4111-8111-111111111111",
          origin: "card:q1",
          run: "run-q1",
          title: "Queued work",
          provider: "claude",
          state: "queued",
          cleanup: { pending: [], recovery: [] },
          host: "host-local",
          start_args: [
            "--title",
            "Queued work",
            "--provider",
            "claude",
            "--composition",
            "core-stage1",
            "do queued task",
          ],
          refused: null,
        },
        {
          request_id: "22222222-2222-4222-8222-222222222222",
          origin: "card:other",
          run: "run-other",
          title: "Other host",
          provider: "claude",
          state: "queued",
          cleanup: { pending: [], recovery: [] },
          host: "host-remote",
          start_args: ["--title", "Other host", "--provider", "claude", "remote task"],
          refused: null,
        },
      ]),
    );

    const calls: AfCall[] = [];
    const responses: AfResult[] = [
      { code: 2, stdout: "", stderr: "af: at_capacity: max_live_runs reached", timedOut: false },
      { code: 3, stdout: "", stderr: "af: busy: lock contention", timedOut: false },
      {
        code: 0,
        stdout:
          '{"requested":"11111111-1111-4111-8111-111111111111","origin":"card:q1","run":"run-q1"}\n',
        stderr: "",
        timedOut: false,
      },
    ];
    const log = vi.fn();
    const loop = new AfQueueLoop({
      db,
      invoker: {
        af: async (call) => {
          calls.push(call);
          return responses.shift() ?? { code: 0, stdout: "", stderr: "", timedOut: false };
        },
      },
      localHostId: "host-local",
      log,
    });

    try {
      const tick1 = await loop.tick();
      expect(tick1.atCapacityRequestIds).toEqual(["11111111-1111-4111-8111-111111111111"]);
      expect(tick1.startedRequestIds).toEqual([]);

      const tick2 = await loop.tick();
      expect(tick2.busyRequestIds).toEqual(["11111111-1111-4111-8111-111111111111"]);
      expect(tick2.startedRequestIds).toEqual([]);

      const tick3 = await loop.tick();
      expect(tick3.startedRequestIds).toEqual(["11111111-1111-4111-8111-111111111111"]);
      expect(calls).toHaveLength(3);
      for (const call of calls) {
        expect(call.human).toBe(false);
        expect(call.cwd).toBe(repo);
        expect(call.argv).toEqual([
          "start",
          "--request-id",
          "11111111-1111-4111-8111-111111111111",
          "--origin",
          "card:q1",
          "--host",
          "host-local",
          "--title",
          "Queued work",
          "--provider",
          "claude",
          "--composition",
          "core-stage1",
          "do queued task",
        ]);
      }

      db.applySnapshot(boardWithQueue(repo, []));
      const tick4 = await loop.tick();
      expect(tick4.startedRequestIds).toEqual([]);
      expect(calls).toHaveLength(3);
    } finally {
      loop.stop();
      db.close();
    }
  });

  it("queue survives server db wipe", async () => {
    const home = tempDir("af-queue-wipe-");
    const repo = tempDir("af-queue-wipe-repo-");
    const dbPath = projectionDbPath(home);

    const requestRow = {
      request_id: "33333333-3333-4333-8333-333333333333",
      origin: "card:wipe",
      run: "run-wipe",
      title: "Survive DB wipe",
      provider: "codex",
      state: "queued" as const,
      cleanup: { pending: [], recovery: [] },
      host: "host-a",
      start_args: [
        "--title",
        "Survive DB wipe",
        "--provider",
        "codex",
        "--exec-arg=--model",
        "--exec-arg=o3",
        "finish task",
      ],
      refused: null,
    };

    const calls1: AfCall[] = [];
    const db1 = new ProjectionDb(dbPath);
    db1.applySnapshot(boardWithQueue(repo, [requestRow]));
    const loop1 = new AfQueueLoop({
      db: db1,
      invoker: {
        af: async (call) => {
          calls1.push(call);
          return { code: 2, stdout: "", stderr: "af: at_capacity", timedOut: false };
        },
      },
      localHostId: "host-a",
    });
    await loop1.tick();
    expect(calls1).toHaveLength(1);
    loop1.stop();
    db1.close();

    rmSync(dbPath, { force: true });

    const calls2: AfCall[] = [];
    const db2 = new ProjectionDb(dbPath);
    db2.applySnapshot(boardWithQueue(repo, [requestRow]));
    const loop2 = new AfQueueLoop({
      db: db2,
      invoker: {
        af: async (call) => {
          calls2.push(call);
          return {
            code: 0,
            stdout:
              '{"requested":"33333333-3333-4333-8333-333333333333","origin":"card:wipe","run":"run-wipe"}\n',
            stderr: "",
            timedOut: false,
          };
        },
      },
      localHostId: "host-a",
    });

    try {
      const result = await loop2.tick();
      expect(result.startedRequestIds).toEqual(["33333333-3333-4333-8333-333333333333"]);
      expect(calls2).toHaveLength(1);
      expect(calls2[0]?.argv).toEqual([
        "start",
        "--request-id",
        "33333333-3333-4333-8333-333333333333",
        "--origin",
        "card:wipe",
        "--host",
        "host-a",
        "--title",
        "Survive DB wipe",
        "--provider",
        "codex",
        "--exec-arg=--model",
        "--exec-arg=o3",
        "finish task",
      ]);
    } finally {
      loop2.stop();
      db2.close();
    }
  });

  it("queue does not double start", async () => {
    const home = tempDir("af-queue-double-");
    const repo = tempDir("af-queue-double-repo-");
    const db = new ProjectionDb(projectionDbPath(home));
    db.applySnapshot(
      boardWithQueue(repo, [
        {
          request_id: "44444444-4444-4444-8444-444444444444",
          origin: "card:dup",
          run: "run-dup",
          title: "Single flight",
          provider: "claude",
          state: "queued",
          cleanup: { pending: [], recovery: [] },
          host: "host-1",
          start_args: ["--title", "Single flight", "--provider", "claude", "task"],
          refused: null,
        },
      ]),
    );

    const gate = Promise.withResolvers<AfResult>();
    const calls: AfCall[] = [];
    const loop = new AfQueueLoop({
      db,
      invoker: {
        af: async (call) => {
          calls.push(call);
          return gate.promise;
        },
      },
      localHostId: "host-1",
    });

    try {
      const p1 = loop.tick();
      const p2 = loop.tick();
      await vi.waitFor(() => expect(calls).toHaveLength(1));
      gate.resolve({
        code: 0,
        stdout:
          '{"requested":"44444444-4444-4444-8444-444444444444","origin":"card:dup","run":"run-dup"}\n',
        stderr: "",
        timedOut: false,
      });
      const [r1, r2] = await Promise.all([p1, p2]);
      expect(r1.startedRequestIds).toEqual(["44444444-4444-4444-8444-444444444444"]);
      expect(r2.startedRequestIds).toEqual([]);
      expect(calls).toHaveLength(1);
    } finally {
      loop.stop();
      db.close();
    }
  });

  it("refused request is not retried", async () => {
    const home = tempDir("af-queue-refused-");
    const repo = tempDir("af-queue-refused-repo-");
    const db = new ProjectionDb(projectionDbPath(home));
    db.applySnapshot(
      boardWithQueue(repo, [
        {
          request_id: "55555555-5555-4555-8555-555555555555",
          origin: "card:refused",
          run: null,
          title: "Refused request",
          provider: "claude",
          state: "cancelled",
          cleanup: { pending: [], recovery: [] },
          host: "host-1",
          start_args: ["--title", "Refused", "--provider", "claude", "task"],
          refused: "on_hold",
        },
        {
          request_id: "66666666-6666-4666-8666-666666666666",
          origin: "card:refused-queued",
          run: null,
          title: "Queued with refused marker",
          provider: "claude",
          state: "queued",
          cleanup: { pending: [], recovery: [] },
          host: "host-1",
          start_args: ["--title", "Refused2", "--provider", "claude", "task"],
          refused: "conflict_state",
        },
      ]),
    );

    const invoke = vi.fn(async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }));
    const loop = new AfQueueLoop({ db, invoker: { af: invoke }, localHostId: "host-1" });

    try {
      await loop.tick();
      await loop.tick();
      expect(invoke).not.toHaveBeenCalled();

      db.applySnapshot(
        boardWithQueue(repo, [
          {
            request_id: "--inject-flag",
            origin: "card:bad-req",
            run: null,
            title: "Bad request id",
            provider: "claude",
            state: "queued",
            cleanup: { pending: [], recovery: [] },
            host: "host-1",
            start_args: ["--title", "Bad", "--provider", "claude", "task"],
            refused: null,
          },
          {
            request_id: "77777777-7777-4777-8777-777777777777",
            origin: "--inject-origin",
            run: null,
            title: "Bad origin",
            provider: "claude",
            state: "queued",
            cleanup: { pending: [], recovery: [] },
            host: "host-1",
            start_args: ["--title", "Bad2", "--provider", "claude", "task"],
            refused: null,
          },
          {
            request_id: "88888888-8888-4888-8888-888888888888",
            origin: "card:nul-arg",
            run: null,
            title: "NUL arg",
            provider: "claude",
            state: "queued",
            cleanup: { pending: [], recovery: [] },
            host: "host-1",
            start_args: ["--title", "Bad\0arg", "--provider", "claude", "task"],
            refused: null,
          },
        ]),
      );
      await loop.tick();
      expect(invoke).not.toHaveBeenCalled();
    } finally {
      await loop.stop();
      db.close();
    }
  });
});
