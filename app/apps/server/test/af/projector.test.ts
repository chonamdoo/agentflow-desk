import {
  closeSync,
  existsSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
  writeSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AfBoardAllSnapshot,
  ProjectionDb,
  projectionDbPath,
  SnapshotValidationError,
} from "../../src/af/projection-db";
import {
  Projector,
  type ProjectorCall,
  type ProjectorResult,
  type WatchErrorNotice,
  type WatchProcess,
} from "../../src/af/projector";

const tempDirs: string[] = [];

function makeTempHome(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-c4-projector-"));
  tempDirs.push(dir);
  return dir;
}

function makeBoardSnapshot(overrides?: {
  cardState?: string;
  desired?: "live" | "paused" | "held" | "aborted" | "done" | "unknown";
  pendingCleanup?: string[];
  includeSecondProject?: boolean;
}): AfBoardAllSnapshot {
  const cardState = overrides?.cardState ?? "WORKING";
  const desired = overrides?.desired ?? "live";
  const pendingCleanup = overrides?.pendingCleanup ?? [];
  const projects: AfBoardAllSnapshot["projects"] = [
    {
      id: "proj-alpha",
      path: "/tmp/repos/alpha",
      kit: {
        version: "2.0.0-alpha.0",
        digest: "sha256:aaa111",
        capabilities: ["afdesk/1", "afdesk/2"],
        differs_from_machine: false,
      },
      board: {
        schema: "af-board/1",
        runs: [
          {
            run: "01950000-0000-7000-8000-000000000001",
            desired,
            intent_pending: false,
            origin: "card:c-1",
            request_id: "11111111-1111-4111-8111-111111111111",
            attempt: { task: "t1", n: 1 },
            waiting_on: cardState === "NEEDS_YOU" ? "human_approval" : "none",
            scope: {
              frozen: false,
              leaves: [{ leaf: "worker-1", members: 2, supervisor_alive: true }],
            },
            cleanup: { pending: pendingCleanup, recovery: [] },
            lock: { held: false },
            card_state: cardState,
            host: "host-local",
            pause_request: false,
            worktree: "/tmp/repos/alpha/.wt/int-0195",
            actions:
              cardState === "NEEDS_YOU"
                ? [
                    {
                      op: "approve",
                      label: "Approve step",
                      argv: [
                        "continue",
                        "--run",
                        "01950000-0000-7000-8000-000000000001",
                        "--approve",
                        "tok-1",
                      ],
                    },
                  ]
                : [],
            waiting: { kind: "none", since: 0, retry_at: null, retries: 0, argv: null },
          },
          {
            run: "01950000-0000-7000-8000-000000000002",
            desired: "done",
            intent_pending: false,
            origin: null,
            request_id: null,
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "READY_TO_MERGE",
            host: null,
            pause_request: false,
            worktree: "/tmp/repos/alpha/.wt/int-0196",
            actions: [],
            waiting: { kind: "none", since: 0, retry_at: null, retries: 0, argv: null },
          },
        ],
        requests: [
          {
            request_id: "22222222-2222-4222-8222-222222222222",
            origin: "card:c-2",
            run: null,
            title: "Queued work",
            provider: "codex",
            state: "queued",
            cleanup: { pending: [], recovery: [] },
            host: "host-local",
            start_args: ["t1"],
            exec_args: [],
            refused: null,
          },
        ],
        prs: [],
        scope: { grade: "A", root: "/sys/fs/cgroup/afdesk" },
        control: { hold: null },
        project: {
          id: "proj-alpha",
          path: "/tmp/repos/alpha",
          registered: true,
          state_root: "/tmp/state",
        },
        cards: [
          {
            key: "card:c-1",
            origin: "card:c-1",
            title: "First card",
            provider: "claude",
            host: "host-local",
            request_id: "11111111-1111-4111-8111-111111111111",
            run: "01950000-0000-7000-8000-000000000001",
            card_state: cardState,
          },
          {
            key: "card:c-2",
            origin: "card:c-2",
            title: "Queued work",
            provider: "codex",
            host: "host-local",
            request_id: "22222222-2222-4222-8222-222222222222",
            run: null,
            card_state: "QUEUED",
          },
          {
            key: "run:01950000-0000-7000-8000-000000000002",
            origin: null,
            title: null,
            provider: null,
            host: null,
            request_id: null,
            run: "01950000-0000-7000-8000-000000000002",
            card_state: "READY_TO_MERGE",
          },
        ],
      },
    },
  ];

  if (overrides?.includeSecondProject) {
    projects.push({
      id: "proj-beta",
      path: "/tmp/repos/beta",
      kit: {
        version: "2.0.0-alpha.0",
        digest: "sha256:bbb222",
        capabilities: ["afdesk/1", "afdesk/2"],
        differs_from_machine: true,
      },
      board: {
        schema: "af-board/1",
        runs: [],
        requests: [],
        prs: [],
        cards: [
          {
            key: "card:b-1",
            origin: "card:b-1",
            title: "Beta card",
            provider: "claude",
            host: "host-local",
            request_id: "33333333-3333-4333-8333-333333333333",
            run: null,
            card_state: "CANCELLED",
          },
        ],
      },
    });
  }

  return {
    schema: "af-board/1",
    projects,
    global: { hold: null, roles: [] },
    state_root: "/tmp/state",
    self: {
      exe: "/opt/af/bin/af",
      sha256: "deadbeef",
      version: "2.0.0-alpha.0",
    },
  };
}

interface ControlledWatchStream {
  emitLine(line: string): void;
  exit(code: number, opts?: { stderr?: string; timedOut?: boolean }): void;
  fail(err: Error): void;
  stopped: boolean;
}

function createControlledWatchFactory(): {
  watches: ControlledWatchStream[];
  calls: ProjectorCall[];
  watchSpawner: (call: ProjectorCall) => WatchProcess;
} {
  const watches: ControlledWatchStream[] = [];
  const calls: ProjectorCall[] = [];

  const watchSpawner = (call: ProjectorCall): WatchProcess => {
    calls.push(call);
    let resolveResult!: (res: ProjectorResult) => void;
    let rejectResult!: (err: Error) => void;
    let settled = false;

    const result = new Promise<ProjectorResult>((resolve, reject) => {
      resolveResult = resolve;
      rejectResult = reject;
    });

    const stream: ControlledWatchStream = {
      stopped: false,
      emitLine: (line: string) => {
        if (!settled && !stream.stopped) {
          call.onLine?.(line);
        }
      },
      exit: (code: number, opts?: { stderr?: string; timedOut?: boolean }) => {
        if (settled) return;
        settled = true;
        resolveResult({
          code,
          stdout: "",
          stderr: opts?.stderr ?? "",
          timedOut: opts?.timedOut ?? false,
        });
      },
      fail: (err: Error) => {
        if (settled) return;
        settled = true;
        rejectResult(err);
      },
    };

    watches.push(stream);

    return {
      result,
      stop: () => {
        stream.stopped = true;
        if (!settled) {
          settled = true;
          resolveResult({ code: 0, stdout: "", stderr: "", timedOut: false });
        }
      },
    };
  };

  return { watches, calls, watchSpawner };
}

async function flushMicrotasks(): Promise<void> {
  for (let i = 0; i < 6; i += 1) {
    await Promise.resolve();
  }
}

afterEach(() => {
  vi.useRealTimers();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M1 C4 projector & projection.db (deterministic fake invoker; real AF_SEAM_BIN awaits K12->C9)", () => {
  it("rebuild equals: deleting projection.db and rebuilding from af status --all --board produces identical dump", async () => {
    const home = makeTempHome();
    const dbPath = projectionDbPath(home);
    const snapshot = makeBoardSnapshot({ cardState: "NEEDS_YOU", includeSecondProject: true });

    const calls: ProjectorCall[] = [];
    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      calls.push(call);
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const { watchSpawner } = createControlledWatchFactory();
    const db1 = new ProjectionDb(dbPath);
    const p1 = new Projector({ db: db1, invoke, watch: watchSpawner, cwd: home });
    await p1.start();
    const dumpBefore = db1.dumpSnapshot();

    expect(db1.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-beta"]);
    expect(db1.getCards()).toHaveLength(4);
    expect(db1.getCard("proj-alpha", "card:c-1")?.card_state).toBe("NEEDS_YOU");
    const run1 = db1.getRun("proj-alpha", "01950000-0000-7000-8000-000000000001");
    expect(run1?.row.actions).toHaveLength(1);
    expect(run1?.row.actions?.[0]?.argv).toEqual([
      "continue",
      "--run",
      "01950000-0000-7000-8000-000000000001",
      "--approve",
      "tok-1",
    ]);

    p1.stop();
    db1.close();

    rmSync(dbPath, { force: true });
    rmSync(`${dbPath}-wal`, { force: true });
    rmSync(`${dbPath}-shm`, { force: true });
    expect(existsSync(dbPath)).toBe(false);

    const db2 = new ProjectionDb(dbPath);
    const p2 = new Projector({ db: db2, invoke, watch: watchSpawner, cwd: home });
    await p2.start();
    const dumpAfter = db2.dumpSnapshot();
    p2.stop();
    db2.close();

    expect(dumpAfter).toEqual(dumpBefore);
    expect(calls.every((c) => c.human !== true)).toBe(true);
  });

  it("watch exit 1 restarts immediately without backoff or error alert (CONTRACTS.md §10)", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    let currentSnapshot = makeBoardSnapshot({ cardState: "WORKING" });

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(currentSnapshot), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const watchErrors: WatchErrorNotice[] = [];
    const { watches, calls: watchCalls, watchSpawner } = createControlledWatchFactory();

    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onWatchError: (err) => watchErrors.push(err),
    });

    await projector.start();
    expect(watches).toHaveLength(1);
    expect(watchCalls[0]?.argv).toEqual(["status", "--all", "--watch", "--events"]);
    expect(watchCalls[0]?.human).toBeFalsy();

    currentSnapshot = makeBoardSnapshot({ cardState: "NEEDS_YOU" });
    watches[0]?.emitLine('{"event":"ledger.appended","run":"r1"}');
    await flushMicrotasks();
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("NEEDS_YOU");

    watches[0]?.exit(1);
    await flushMicrotasks();

    expect(watches).toHaveLength(2);
    expect(watchErrors).toHaveLength(0);
    expect(projector.getWatchState().consecutiveErrors).toBe(0);
    expect(projector.getWatchState().exitOneRestarts).toBe(1);
    expect(projector.getWatchState().inboxAlert).toBe(false);

    currentSnapshot = makeBoardSnapshot({ cardState: "READY_TO_MERGE", desired: "done" });
    watches[1]?.emitLine('{"event":"run.done","run":"r1"}');
    await flushMicrotasks();
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("READY_TO_MERGE");

    projector.stop();
    db.close();
  });

  it("missed event heals in 10s via periodic af status --all --board poll", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    let currentSnapshot = makeBoardSnapshot({ cardState: "WORKING" });

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(currentSnapshot), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const { watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
    await projector.start();
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    currentSnapshot = makeBoardSnapshot({ cardState: "PAUSED", desired: "paused" });

    await vi.advanceTimersByTimeAsync(9_500);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    await vi.advanceTimersByTimeAsync(500);
    await flushMicrotasks();
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("PAUSED");
    expect(db.getRun("proj-alpha", "01950000-0000-7000-8000-000000000001")?.desired).toBe("paused");

    projector.stop();
    db.close();
  });

  it("corrupt db is rebuilt automatically on corrupt bytes and on schema mismatch (#39177)", async () => {
    const home = makeTempHome();
    const dbPath = projectionDbPath(home);
    const snapshot = makeBoardSnapshot({ cardState: "WORKING", includeSecondProject: true });

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };
    const { watchSpawner } = createControlledWatchFactory();

    const initialDb = new ProjectionDb(dbPath);
    const p0 = new Projector({ db: initialDb, invoke, watch: watchSpawner, cwd: home });
    await p0.start();
    const expectedDump = initialDb.dumpSnapshot();
    p0.stop();
    initialDb.close();

    writeFileSync(dbPath, "CORRUPT_BYTES_NOT_A_VALID_SQLITE_DATABASE_HEADER_XYZ");
    writeFileSync(`${dbPath}-wal`, "GARBAGE_WAL_BYTES");

    const rebuiltFromCorrupt = new ProjectionDb(dbPath);
    expect(rebuiltFromCorrupt.getStats().rebuiltOnOpen).toBe(true);
    expect(rebuiltFromCorrupt.getStats().rebuildCount).toBe(1);
    const p1 = new Projector({ db: rebuiltFromCorrupt, invoke, watch: watchSpawner, cwd: home });
    await p1.start();
    expect(rebuiltFromCorrupt.dumpSnapshot()).toEqual(expectedDump);
    p1.stop();
    rebuiltFromCorrupt.close();

    rmSync(dbPath, { force: true });
    const mismatched = new DatabaseSync(dbPath);
    mismatched.exec("CREATE TABLE projects (id TEXT PRIMARY KEY, wrong_col TEXT);");
    mismatched.close();

    const rebuiltFromMismatch = new ProjectionDb(dbPath);
    expect(rebuiltFromMismatch.getStats().rebuiltOnOpen).toBe(true);
    const p2 = new Projector({ db: rebuiltFromMismatch, invoke, watch: watchSpawner, cwd: home });
    await p2.start();
    expect(rebuiltFromMismatch.dumpSnapshot()).toEqual(expectedDump);
    p2.stop();
    rebuiltFromMismatch.close();
  });

  it("rebuilds automatically when header is wiped or mid-page bytes beyond page 0 are corrupted with header intact", async () => {
    const home = makeTempHome();
    const dbPath = projectionDbPath(home);
    const db = new ProjectionDb(dbPath);
    const largeSnapshot = makeBoardSnapshot({ cardState: "WORKING" });
    const alphaBoard = largeSnapshot.projects[0]?.board;
    if (alphaBoard) {
      for (let i = 10; i < 90; i += 1) {
        alphaBoard.runs.push({
          run: `01950000-0000-7000-8000-${String(i).padStart(12, "0")}`,
          desired: "live",
          intent_pending: false,
          origin: `card:bulk-${i}`,
          request_id: null,
          attempt: { task: "t1", n: 1 },
          waiting_on: "none",
          scope: { frozen: false, leaves: [] },
          cleanup: { pending: [], recovery: [] },
          lock: { held: false },
          card_state: "WORKING",
          worktree: `/tmp/repos/alpha/.wt/int-bulk-${i}-${"x".repeat(200)}`,
        });
      }
    }
    db.applySnapshot(largeSnapshot);
    db.close();

    const fileSize = statSync(dbPath).size;
    expect(fileSize).toBeGreaterThan(8192);

    const fd = openSync(dbPath, "r+");
    try {
      const corruptChunk = Buffer.alloc(4096, 0xff);
      writeSync(fd, corruptChunk, 0, corruptChunk.length, 4096);
    } finally {
      closeSync(fd);
    }

    const headerCheck = readFileSync(dbPath).subarray(0, 16).toString("utf8");
    expect(headerCheck).toBe("SQLite format 3\0");

    const reopenedAfterMidPageCorrupt = new ProjectionDb(dbPath);
    expect(reopenedAfterMidPageCorrupt.getStats().rebuiltOnOpen).toBe(true);
    expect(reopenedAfterMidPageCorrupt.getStats().rebuildCount).toBe(1);

    const snapAfter = makeBoardSnapshot({ cardState: "READY_TO_MERGE", desired: "done" });
    reopenedAfterMidPageCorrupt.applySnapshot(snapAfter);
    expect(reopenedAfterMidPageCorrupt.getCard("proj-alpha", "card:c-1")?.card_state).toBe(
      "READY_TO_MERGE",
    );
    expect(reopenedAfterMidPageCorrupt.getBoardMeta("proj-alpha")?.scope?.grade).toBe("A");

    writeFileSync(dbPath, "RUNTIME_CORRUPTION_HEADER_WIPED");
    reopenedAfterMidPageCorrupt.applySnapshot(snapAfter);
    expect(reopenedAfterMidPageCorrupt.getStats().rebuildCount).toBe(2);
    expect(reopenedAfterMidPageCorrupt.getCard("proj-alpha", "card:c-1")?.card_state).toBe(
      "READY_TO_MERGE",
    );
    reopenedAfterMidPageCorrupt.close();

    const dbRuntimeCorrupt = new ProjectionDb(dbPath);
    dbRuntimeCorrupt.applySnapshot(snapAfter);
    const interferingProcess = new DatabaseSync(dbPath);
    interferingProcess.exec("DROP TABLE runs;");
    interferingProcess.close();

    expect(readFileSync(dbPath).subarray(0, 16).toString("utf8")).toBe("SQLite format 3\0");
    dbRuntimeCorrupt.applySnapshot(snapAfter);
    expect(dbRuntimeCorrupt.getStats().rebuildCount).toBe(1);
    expect(dbRuntimeCorrupt.getCard("proj-alpha", "card:c-1")?.card_state).toBe("READY_TO_MERGE");
    dbRuntimeCorrupt.close();
  });

  it("periodic reconcile runs every 10s and converges stranded aborting run within 30s (X28 desktop column, fake invoker; real AF_SEAM_BIN awaits K12->C9)", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    let converged = false;
    const reconcileCalls: ProjectorCall[] = [];

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "reconcile") {
        reconcileCalls.push(call);
        converged = true;
        return {
          code: 0,
          stdout: JSON.stringify({ converged: true }),
          stderr: "",
          timedOut: false,
        };
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        const snap = converged
          ? makeBoardSnapshot({ cardState: "CANCELLED", desired: "aborted", pendingCleanup: [] })
          : makeBoardSnapshot({
              cardState: "ABORTING",
              desired: "aborted",
              pendingCleanup: ["promote", "rmdir"],
            });
        return { code: 0, stdout: JSON.stringify(snap), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const { watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
    await projector.start();

    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("ABORTING");
    expect(reconcileCalls).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(20_000);
    await flushMicrotasks();

    expect(reconcileCalls.length).toBeGreaterThanOrEqual(2);
    expect(reconcileCalls[0]?.argv).toEqual(["reconcile", "--all", "--timeout", "5"]);
    expect(reconcileCalls[0]?.kind).toBe("write");
    expect(reconcileCalls[0]?.human).toBeFalsy();
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("CANCELLED");
    expect(
      db.getRun("proj-alpha", "01950000-0000-7000-8000-000000000001")?.row.cleanup.pending,
    ).toEqual([]);

    projector.stop();
    db.close();
  });

  it("watch error exit backs off without cpu spin (<= 2 restarts per 5s window, surfaces INBOX alert on 2nd failure, #565)", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return {
          code: 0,
          stdout: JSON.stringify(makeBoardSnapshot()),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const watchNotices: WatchErrorNotice[] = [];
    let recoveredCount = 0;
    let shouldCrashWatch = true;
    const watches: ControlledWatchStream[] = [];
    const watchSpawner = (call: ProjectorCall): WatchProcess => {
      const factory = createControlledWatchFactory();
      const proc = factory.watchSpawner(call);
      const stream = factory.watches[0];
      if (stream) {
        watches.push(stream);
        if (shouldCrashWatch) {
          queueMicrotask(() => {
            stream.exit(2, { stderr: "tools.lock.json missing" });
          });
        }
      }
      return proc;
    };

    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onWatchError: (notice) => watchNotices.push(notice),
      onWatchRecovered: () => {
        recoveredCount += 1;
      },
    });

    await projector.start();
    await flushMicrotasks();
    expect(watches).toHaveLength(1);
    expect(watchNotices).toHaveLength(0);
    expect(projector.getWatchState().status).toBe("backoff");

    await vi.advanceTimersByTimeAsync(2_000);
    await flushMicrotasks();
    expect(watches).toHaveLength(2);
    expect(watchNotices).toHaveLength(1);
    expect(watchNotices[0]?.consecutiveErrors).toBe(2);
    expect(projector.getWatchState().inboxAlert).toBe(true);

    await vi.advanceTimersByTimeAsync(3_000);
    await flushMicrotasks();

    const totalRestartsIn5sWindow = watches.length - 1;
    expect(totalRestartsIn5sWindow).toBeLessThanOrEqual(2);
    expect(totalRestartsIn5sWindow).toBe(1);

    shouldCrashWatch = false;
    await vi.advanceTimersByTimeAsync(1_000);
    await flushMicrotasks();
    expect(watches).toHaveLength(3);

    watches[2]?.emitLine('{"event":"recovered"}');
    await flushMicrotasks();
    expect(projector.getWatchState().consecutiveErrors).toBe(0);
    expect(projector.getWatchState().inboxAlert).toBe(false);
    expect(projector.getWatchState().status).toBe("watching");
    expect(recoveredCount).toBe(1);

    projector.stop();
    db.close();
  });

  it("coalesces concurrent watch triggers and periodic poll into single flight (#40312)", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    let boardCallCount = 0;
    let activeBoardCalls = 0;
    let maxConcurrentBoardCalls = 0;
    const pendingResolvers: Array<(res: ProjectorResult) => void> = [];

    const invoke = (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        boardCallCount += 1;
        activeBoardCalls += 1;
        maxConcurrentBoardCalls = Math.max(maxConcurrentBoardCalls, activeBoardCalls);
        if (boardCallCount === 1) {
          activeBoardCalls -= 1;
          return Promise.resolve({
            code: 0,
            stdout: JSON.stringify(makeBoardSnapshot({ cardState: "WORKING" })),
            stderr: "",
            timedOut: false,
          });
        }
        return new Promise<ProjectorResult>((resolve) => {
          pendingResolvers.push((res) => {
            activeBoardCalls -= 1;
            resolve(res);
          });
        });
      }
      return Promise.resolve({ code: 0, stdout: "{}", stderr: "", timedOut: false });
    };

    const { watches, watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
    await projector.start();
    expect(boardCallCount).toBe(1);

    watches[0]?.emitLine('{"seq":1}');
    await flushMicrotasks();
    expect(boardCallCount).toBe(2);
    expect(pendingResolvers).toHaveLength(1);

    for (let i = 2; i <= 6; i += 1) {
      watches[0]?.emitLine(`{"seq":${i}}`);
    }
    await vi.advanceTimersByTimeAsync(10_000);
    await flushMicrotasks();

    expect(boardCallCount).toBe(2);
    expect(maxConcurrentBoardCalls).toBe(1);

    pendingResolvers.shift()?.({
      code: 0,
      stdout: JSON.stringify(makeBoardSnapshot({ cardState: "NEEDS_YOU" })),
      stderr: "",
      timedOut: false,
    });
    await flushMicrotasks();

    expect(boardCallCount).toBe(3);
    expect(pendingResolvers).toHaveLength(1);
    expect(maxConcurrentBoardCalls).toBe(1);

    pendingResolvers.shift()?.({
      code: 0,
      stdout: JSON.stringify(makeBoardSnapshot({ cardState: "READY_TO_MERGE", desired: "done" })),
      stderr: "",
      timedOut: false,
    });
    await flushMicrotasks();

    expect(boardCallCount).toBe(3);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("READY_TO_MERGE");

    projector.stop();
    db.close();
  });

  it("never reads ledger or control files directly and never passes human: true", async () => {
    const serverSrc = resolve(import.meta.dirname, "../../src/af");
    const combined = [
      "projection-types.ts",
      "projection-validate.ts",
      "projection-sqlite.ts",
      "projection-store.ts",
      "projection-git.ts",
      "projection-db.ts",
      "projector.ts",
    ]
      .map((file) => readFileSync(join(serverSrc, file), "utf8"))
      .join("\n");

    expect(combined).not.toMatch(/ledger\.jsonl/);
    expect(combined).not.toMatch(/control\.jsonl/);
    expect(combined).not.toMatch(/abort\.intent/);
    expect(combined).not.toMatch(/aborted\.json/);
    expect(combined).not.toMatch(/AF_HUMAN_SURFACE/);
    expect(combined).not.toMatch(/human\s*:\s*true/);
  });

  it("stop prevents late in-flight snapshot writes and cancels pending timers", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    let boardCallCount = 0;
    const delayed: { resolve: ((res: ProjectorResult) => void) | null } = { resolve: null };

    const invoke = (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        boardCallCount += 1;
        if (boardCallCount === 1) {
          return Promise.resolve({
            code: 0,
            stdout: JSON.stringify(makeBoardSnapshot({ cardState: "WORKING" })),
            stderr: "",
            timedOut: false,
          });
        }
        return new Promise<ProjectorResult>((resolve) => {
          delayed.resolve = resolve;
        });
      }
      return Promise.resolve({ code: 0, stdout: "{}", stderr: "", timedOut: false });
    };

    const { watches, watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
    await projector.start();

    watches[0]?.emitLine('{"seq":1}');
    await flushMicrotasks();
    expect(boardCallCount).toBe(2);

    projector.stop();
    expect(watches[0]?.stopped).toBe(true);

    delayed.resolve?.({
      code: 0,
      stdout: JSON.stringify(makeBoardSnapshot({ cardState: "CANCELLED", desired: "aborted" })),
      stderr: "",
      timedOut: false,
    });
    await flushMicrotasks();

    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    await vi.advanceTimersByTimeAsync(60_000);
    await flushMicrotasks();
    expect(boardCallCount).toBe(2);
    db.close();
  });

  it("per-project atomic replacement prunes removed projects and rolls back failed transactions", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    const twoProjects = makeBoardSnapshot({ cardState: "WORKING", includeSecondProject: true });
    db.applySnapshot(twoProjects);
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-beta"]);

    const brokenProject = {
      id: "proj-alpha",
      path: "/tmp/repos/alpha",
      kit: null,
      board: {
        schema: "af-board/1",
        runs: [
          {
            run: "dup-run",
            desired: "live" as const,
            intent_pending: false,
            origin: "card:c-1",
            request_id: null,
            attempt: null,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "WORKING",
          },
          {
            run: "dup-run",
            desired: "live" as const,
            intent_pending: false,
            origin: "card:c-1",
            request_id: null,
            attempt: null,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "WORKING",
          },
        ],
        cards: [],
      },
    };

    expect(() => db.applySnapshot({ schema: "af-board/1", projects: [brokenProject] })).toThrow();
    expect(db.getRuns("proj-alpha")).toHaveLength(2);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    const oneProject = makeBoardSnapshot({
      cardState: "PAUSED",
      desired: "paused",
      includeSecondProject: false,
    });
    db.applySnapshot(oneProject);
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha"]);
    expect(db.getCard("proj-beta", "card:b-1")).toBeNull();
    db.close();
  });

  it("works directly with standalone C3-style ProjectorInvoker without separate watch spawner and serializes reconcile", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    let currentState = "WORKING";
    let resolveWatch!: (res: ProjectorResult) => void;
    let watchOnLine: ((line: string) => void) | undefined;
    let watchCallCount = 0;
    let reconcileInFlight = 0;
    let maxReconcileInFlight = 0;
    const reconcileResolvers: Array<(res: ProjectorResult) => void> = [];

    const invoke = (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return Promise.resolve({
          code: 0,
          stdout: JSON.stringify(makeBoardSnapshot({ cardState: currentState })),
          stderr: "",
          timedOut: false,
        });
      }
      if (call.argv[0] === "status" && call.argv.includes("--watch")) {
        watchCallCount += 1;
        watchOnLine = call.onLine;
        return new Promise<ProjectorResult>((resolve) => {
          resolveWatch = resolve;
        });
      }
      if (call.argv[0] === "reconcile") {
        reconcileInFlight += 1;
        maxReconcileInFlight = Math.max(maxReconcileInFlight, reconcileInFlight);
        return new Promise<ProjectorResult>((resolve) => {
          reconcileResolvers.push((res) => {
            reconcileInFlight -= 1;
            resolve(res);
          });
        });
      }
      return Promise.resolve({ code: 0, stdout: "{}", stderr: "", timedOut: false });
    };

    const projector = new Projector({ db, invoke, cwd: home });
    await projector.start();
    expect(watchCallCount).toBe(1);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    currentState = "NEEDS_YOU";
    watchOnLine?.('{"event":"tick"}');
    await flushMicrotasks();
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("NEEDS_YOU");

    await vi.advanceTimersByTimeAsync(20_000);
    await flushMicrotasks();
    expect(reconcileResolvers).toHaveLength(1);
    expect(maxReconcileInFlight).toBe(1);

    reconcileResolvers.shift()?.({ code: 0, stdout: "{}", stderr: "", timedOut: false });
    await flushMicrotasks();

    projector.stop();
    resolveWatch({ code: 0, stdout: "", stderr: "", timedOut: false });
    await flushMicrotasks();
    expect(watchCallCount).toBe(1);
    db.close();
  });

  it("consecutive fast 0-line watch exit 1 backs off without cpu spin and raises INBOX alert (#565)", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return {
          code: 0,
          stdout: JSON.stringify(makeBoardSnapshot()),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const watchNotices: WatchErrorNotice[] = [];
    const watches: ControlledWatchStream[] = [];
    let failFastExitOne = true;

    const watchSpawner = (call: ProjectorCall): WatchProcess => {
      const factory = createControlledWatchFactory();
      const proc = factory.watchSpawner(call);
      const stream = factory.watches[0];
      if (stream) {
        watches.push(stream);
        if (failFastExitOne) {
          queueMicrotask(() => {
            stream.exit(1, { stderr: "ledger unreadable" });
          });
        }
      }
      return proc;
    };

    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onWatchError: (notice) => watchNotices.push(notice),
    });

    await projector.start();
    await flushMicrotasks();
    expect(watches).toHaveLength(1);
    expect(projector.getWatchState().status).toBe("backoff");
    expect(projector.getWatchState().exitOneRestarts).toBe(0);
    expect(watchNotices).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(2_000);
    await flushMicrotasks();
    expect(watches).toHaveLength(2);
    expect(watchNotices).toHaveLength(1);
    expect(watchNotices[0]?.code).toBe(1);
    expect(projector.getWatchState().inboxAlert).toBe(true);

    await vi.advanceTimersByTimeAsync(3_000);
    await flushMicrotasks();
    expect(watches.length - 1).toBe(1);

    failFastExitOne = false;
    await vi.advanceTimersByTimeAsync(1_000);
    await flushMicrotasks();
    expect(watches).toHaveLength(3);

    await vi.advanceTimersByTimeAsync(5_000);
    await flushMicrotasks();
    watches[2]?.exit(1);
    await flushMicrotasks();

    expect(watches).toHaveLength(4);
    expect(projector.getWatchState().exitOneRestarts).toBe(1);
    expect(projector.getWatchState().consecutiveErrors).toBe(0);
    expect(projector.getWatchState().inboxAlert).toBe(false);

    projector.stop();
    db.close();
  });

  it("lifecycleEpoch prevents duplicate watch loops, leaked timers, and stale writes across stop()->start() races", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const { watches, watchSpawner } = createControlledWatchFactory();
    const watchErrors: WatchErrorNotice[] = [];
    const boardResolvers: Array<(res: ProjectorResult) => void> = [];
    const watchSignals: AbortSignal[] = [];
    let boardCalls = 0;

    const invoke = (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        boardCalls += 1;
        return new Promise<ProjectorResult>((resolve) => {
          boardResolvers.push(resolve);
        });
      }
      if (call.argv[0] === "status" && call.argv.includes("--watch")) {
        if (call.signal) watchSignals.push(call.signal);
        return new Promise<ProjectorResult>(() => {});
      }
      return Promise.resolve({ code: 0, stdout: "{}", stderr: "", timedOut: false });
    };

    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onWatchError: (notice) => watchErrors.push(notice),
    });

    const firstStart = projector.start();
    expect(boardCalls).toBe(1);
    projector.stop();

    const secondStart = projector.start();
    expect(boardCalls).toBe(2);

    boardResolvers[0]?.({
      code: 0,
      stdout: JSON.stringify(makeBoardSnapshot({ cardState: "CANCELLED", desired: "aborted" })),
      stderr: "",
      timedOut: false,
    });
    await firstStart;
    await flushMicrotasks();

    expect(watches).toHaveLength(0);
    expect(db.getCard("proj-alpha", "card:c-1")).toBeNull();

    boardResolvers[1]?.({
      code: 0,
      stdout: JSON.stringify(makeBoardSnapshot({ cardState: "WORKING", desired: "live" })),
      stderr: "",
      timedOut: false,
    });
    await secondStart;
    await flushMicrotasks();

    expect(watches).toHaveLength(1);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    const watchResolvers: Array<(res: ProjectorResult) => void> = [];
    const delayedExitSpawner = (call: ProjectorCall): WatchProcess => {
      const factory = createControlledWatchFactory();
      const stream = factory.watchSpawner(call);
      return {
        result: new Promise<ProjectorResult>((resolve) => {
          watchResolvers.push(resolve);
        }),
        stop: stream.stop,
      };
    };

    const projector2 = new Projector({
      db,
      invoke: (call) => {
        if (call.argv[0] === "status" && call.argv.includes("--board")) {
          return Promise.resolve({
            code: 0,
            stdout: JSON.stringify(makeBoardSnapshot()),
            stderr: "",
            timedOut: false,
          });
        }
        return invoke(call);
      },
      watch: delayedExitSpawner,
      cwd: home,
      onWatchError: (notice) => watchErrors.push(notice),
    });

    await projector2.start();
    projector2.stop();
    await projector2.start();
    watchResolvers[0]?.({ code: 0, stdout: "", stderr: "", timedOut: false });
    await flushMicrotasks();
    await vi.advanceTimersByTimeAsync(5_000);
    await flushMicrotasks();

    expect(watchErrors).toHaveLength(0);
    expect(projector2.getStats().watchStartCount).toBe(2);

    projector.stop();
    projector2.stop();

    const signalProjector = new Projector({ db, invoke, cwd: home });
    const sigStart = signalProjector.start();
    boardResolvers[2]?.({
      code: 0,
      stdout: JSON.stringify(makeBoardSnapshot()),
      stderr: "",
      timedOut: false,
    });
    await sigStart;
    expect(watchSignals).toHaveLength(1);
    expect(watchSignals[0]?.aborted).toBe(false);
    signalProjector.stop();
    expect(watchSignals[0]?.aborted).toBe(true);

    db.close();
  });

  it("guards unhandled rejections when watch spawner or user callbacks throw and deduplicates watch error edges", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const reportedErrors: unknown[] = [];
    const watchNotices: WatchErrorNotice[] = [];
    let attempt = 0;

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return {
          code: 0,
          stdout: JSON.stringify(makeBoardSnapshot()),
          stderr: "",
          timedOut: false,
        };
      }
      if (call.argv[0] === "reconcile") {
        return { code: 3, stdout: "", stderr: "busy", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const watchSpawner = (call: ProjectorCall): WatchProcess => {
      attempt += 1;
      if (attempt === 1) {
        throw new Error("sync watch spawn failure");
      }
      const factory = createControlledWatchFactory();
      const proc = factory.watchSpawner(call);
      const stream = factory.watches[0];
      if (stream && attempt <= 3) {
        queueMicrotask(() => {
          stream.exit(2, { stderr: "persistent error" });
        });
      }
      return proc;
    };

    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onError: (err) => {
        reportedErrors.push(err);
        throw new Error("user onError threw");
      },
      onWatchError: (notice) => {
        watchNotices.push(notice);
        throw new Error("user onWatchError threw");
      },
    });

    await projector.start();
    await flushMicrotasks();
    expect(projector.getWatchState().consecutiveErrors).toBe(1);

    await vi.advanceTimersByTimeAsync(2_000);
    await flushMicrotasks();
    expect(projector.getWatchState().consecutiveErrors).toBe(2);
    expect(watchNotices).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(4_000);
    await flushMicrotasks();
    expect(projector.getWatchState().consecutiveErrors).toBe(3);
    expect(watchNotices).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(4_000);
    await flushMicrotasks();
    expect(reportedErrors).toHaveLength(1);

    projector.stop();
    db.close();
  });

  it("applySnapshot isolates invalid project rows without blocking valid projects, pruning, or meta", () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const initial = makeBoardSnapshot({ cardState: "WORKING", includeSecondProject: true });
    db.applySnapshot(initial);
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-beta"]);

    const partialBadSnapshot = {
      schema: "af-board/1" as const,
      state_root: "/tmp/updated-state",
      global: { hold: null, roles: [] },
      projects: [
        {
          id: "proj-alpha",
          path: "/tmp/repos/alpha",
          kit: null,
          board: {
            schema: "af-board/1",
            runs: [
              {
                run: "",
                desired: "live" as const,
                intent_pending: false,
                origin: "card:c-1",
                request_id: null,
                attempt: null,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "WORKING",
              },
            ],
            cards: [],
          },
        },
        {
          id: "proj-gamma",
          path: "/tmp/repos/gamma",
          kit: null,
          board: {
            schema: "af-board/1",
            runs: [],
            cards: [
              {
                key: "card:g-1",
                origin: "card:g-1",
                title: "Gamma task",
                provider: "claude",
                host: "host-local",
                request_id: "44444444-4444-4444-8444-444444444444",
                run: null,
                card_state: "QUEUED",
              },
            ],
          },
        },
      ],
    };

    expect(() => db.applySnapshot(partialBadSnapshot)).toThrow(SnapshotValidationError);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");
    expect(db.getCard("proj-gamma", "card:g-1")?.card_state).toBe("QUEUED");
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-gamma"]);
    expect(db.getMeta("state_root")).toBe("/tmp/updated-state");
    db.close();
  });

  it("Projector refresh commits valid projects, prunes stale projects, and notifies snapshot even when one project row is malformed", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    const snapshots: AfBoardAllSnapshot[] = [];
    const errors: unknown[] = [];

    let pass = 0;
    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        pass += 1;
        if (pass === 1) {
          return {
            code: 0,
            stdout: JSON.stringify(
              makeBoardSnapshot({ cardState: "WORKING", includeSecondProject: true }),
            ),
            stderr: "",
            timedOut: false,
          };
        }
        return {
          code: 0,
          stdout: JSON.stringify({
            schema: "af-board/1",
            state_root: "/tmp/partial-state",
            global: { hold: null, roles: [] },
            projects: [
              {
                id: "proj-alpha",
                path: "/tmp/repos/alpha",
                kit: null,
                board: {
                  schema: "af-board/1",
                  runs: [
                    {
                      run: "",
                      desired: "live",
                      intent_pending: false,
                      origin: "card:c-1",
                      request_id: null,
                      attempt: null,
                      waiting_on: "none",
                      scope: { frozen: false, leaves: [] },
                      cleanup: { pending: [], recovery: [] },
                      lock: { held: false },
                      card_state: "WORKING",
                    },
                  ],
                  cards: [],
                },
              },
              {
                id: "proj-gamma",
                path: "/tmp/repos/gamma",
                kit: null,
                board: {
                  schema: "af-board/1",
                  runs: [],
                  cards: [
                    {
                      key: "card:g-1",
                      origin: "card:g-1",
                      title: "Gamma live",
                      provider: "codex",
                      host: "host-local",
                      request_id: "55555555-5555-4555-8555-555555555555",
                      run: null,
                      card_state: "QUEUED",
                    },
                  ],
                },
              },
            ],
          }),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const { watches, watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onSnapshot: (s) => snapshots.push(s),
      onError: (e) => errors.push(e),
    });

    await projector.start();
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-beta"]);
    expect(snapshots).toHaveLength(1);
    const firstRefreshAt = projector.getStats().lastRefreshAt;

    watches[0]?.emitLine('{"event":"partial_bad"}');
    await flushMicrotasks();

    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(SnapshotValidationError);
    expect(snapshots).toHaveLength(2);
    expect(snapshots[1]?.projects.map((p) => p.id)).toEqual(["proj-gamma"]);
    expect(projector.getStats().lastRefreshAt).not.toBeNull();
    expect(projector.getStats().lastRefreshAt).toBeGreaterThanOrEqual(firstRefreshAt ?? 0);
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-gamma"]);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");
    expect(db.getCard("proj-gamma", "card:g-1")?.card_state).toBe("QUEUED");
    expect(db.getCard("proj-beta", "card:b-1")).toBeNull();
    expect(db.getMeta("state_root")).toBe("/tmp/partial-state");

    projector.stop();
    db.close();
  });

  it("does not treat repeated non-JSON watch noise lines + exit 1 as healthy rollover and guards stop rejection", async () => {
    vi.useFakeTimers();
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return {
          code: 0,
          stdout: JSON.stringify(makeBoardSnapshot()),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const watchNotices: WatchErrorNotice[] = [];
    const watches: ControlledWatchStream[] = [];
    let emitGarbageAndCrash = true;

    const watchSpawner = (call: ProjectorCall): WatchProcess => {
      const factory = createControlledWatchFactory();
      const proc = factory.watchSpawner(call);
      const stream = factory.watches[0];
      if (stream) {
        watches.push(stream);
        if (emitGarbageAndCrash) {
          queueMicrotask(() => {
            stream.emitLine("panic: unexpected stderr leaked to stdout");
            stream.exit(1);
          });
        }
      }
      return {
        result: proc.result,
        stop: () => {
          stream?.fail(new Error("rejected on stop"));
        },
      };
    };

    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onWatchError: (notice) => watchNotices.push(notice),
    });

    await projector.start();
    await flushMicrotasks();
    expect(watches).toHaveLength(1);
    expect(projector.getWatchState().exitOneRestarts).toBe(0);
    expect(projector.getWatchState().consecutiveErrors).toBe(1);
    expect(projector.getWatchState().status).toBe("backoff");

    await vi.advanceTimersByTimeAsync(2_000);
    await flushMicrotasks();
    expect(watches).toHaveLength(2);
    expect(projector.getWatchState().consecutiveErrors).toBe(2);
    expect(projector.getWatchState().inboxAlert).toBe(true);
    expect(watchNotices).toHaveLength(1);

    emitGarbageAndCrash = false;
    await vi.advanceTimersByTimeAsync(4_000);
    await flushMicrotasks();
    expect(watches).toHaveLength(3);

    watches[2]?.emitLine('{"event":"valid_json"}');
    await flushMicrotasks();
    expect(projector.getWatchState().consecutiveErrors).toBe(0);
    expect(projector.getWatchState().inboxAlert).toBe(false);

    projector.stop();
    await flushMicrotasks();
    db.close();
  });

  it("applySnapshot preserves all valid projects across mid-snapshot corruption firing after proj-alpha commits", () => {
    const home = makeTempHome();
    const dbPath = projectionDbPath(home);
    const db = new ProjectionDb(dbPath);
    const initial = makeBoardSnapshot({ cardState: "WORKING", includeSecondProject: true });
    db.applySnapshot(initial);

    const corruptPath = join(home, "corrupt.db");
    writeFileSync(corruptPath, "CORRUPT_BYTES_NOT_A_VALID_SQLITE_DATABASE_HEADER_XYZ");
    const corrupt = new DatabaseSync(corruptPath);
    const exec = DatabaseSync.prototype.exec;
    let openedTransactions = 0;
    const failAfterFirstProject = vi
      .spyOn(DatabaseSync.prototype, "exec")
      .mockImplementation(function (this: DatabaseSync, sql) {
        if (sql === "BEGIN IMMEDIATE;" && ++openedTransactions === 2) {
          expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("READY_TO_MERGE");
          return exec.call(corrupt, "SELECT * FROM sqlite_schema;");
        }
        return exec.call(this, sql);
      });

    const updated = makeBoardSnapshot({
      cardState: "READY_TO_MERGE",
      desired: "done",
      includeSecondProject: true,
    });
    try {
      db.applySnapshot(updated);
    } finally {
      failAfterFirstProject.mockRestore();
      corrupt.close();
    }
    expect(db.getStats().rebuildCount).toBe(1);
    expect(db.getProjects().map((p) => p.id)).toEqual(["proj-alpha", "proj-beta"]);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("READY_TO_MERGE");
    expect(db.getCard("proj-beta", "card:b-1")?.card_state).toBe("CANCELLED");
    expect(db.getMeta("board_schema")).toBe("af-board/1");
    db.close();
  });

  it("rethrows non-corruption DB write failures without updating lastRefreshAt or emitting onSnapshot", async () => {
    const home = makeTempHome();
    const dbPath = projectionDbPath(home);
    const db = new ProjectionDb(dbPath);

    let pass = 0;
    const snapshots: AfBoardAllSnapshot[] = [];
    const errors: unknown[] = [];

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        pass += 1;
        return {
          code: 0,
          stdout: JSON.stringify(
            makeBoardSnapshot({ cardState: pass === 1 ? "WORKING" : "NEEDS_YOU" }),
          ),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const { watches, watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onSnapshot: (s) => snapshots.push(s),
      onError: (e) => errors.push(e),
    });

    await projector.start();
    const initialRefreshAt = projector.getStats().lastRefreshAt;
    expect(snapshots).toHaveLength(1);

    const blocker = new DatabaseSync(dbPath);
    try {
      blocker.exec("BEGIN IMMEDIATE;");
      await flushMicrotasks();
      watches[0]?.emitLine('{"event":"write_blocked"}');
      await flushMicrotasks();
    } finally {
      blocker.close();
    }

    expect(errors).toHaveLength(1);
    expect(errors[0]).toMatchObject({ code: "ERR_SQLITE_ERROR", errcode: 5 });
    expect(errors[0]).not.toBeInstanceOf(SnapshotValidationError);
    expect(snapshots).toHaveLength(1);
    expect(projector.getStats().lastRefreshAt).toBe(initialRefreshAt);
    expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("WORKING");

    projector.stop();
    db.close();
  }, 12_000);

  it("synchronous post-spawn stop() guards rejecting watch result without unhandledRejection", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));

    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    process.on("unhandledRejection", onUnhandled);

    let stopCalled = 0;
    let projector!: Projector;

    try {
      const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
        if (call.argv[0] === "status" && call.argv.includes("--board")) {
          return {
            code: 0,
            stdout: JSON.stringify(makeBoardSnapshot()),
            stderr: "",
            timedOut: false,
          };
        }
        return { code: 0, stdout: "{}", stderr: "", timedOut: false };
      };

      const watchSpawner = (): WatchProcess => {
        projector.stop();
        return {
          result: Promise.reject(new Error("rejected synchronously after stop")),
          stop: () => {
            stopCalled += 1;
          },
        };
      };

      projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
      await projector.start();
      await flushMicrotasks();

      expect(stopCalled).toBe(1);
      expect(unhandled).toEqual([]);
    } finally {
      process.off("unhandledRejection", onUnhandled);
      projector?.stop();
      db.close();
    }
  });

  it("synchronously throwing invoke does not wedge reconcile single-flight", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    let reconcileCalls = 0;
    const errors: unknown[] = [];
    const invoke = (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "reconcile") {
        reconcileCalls += 1;
        throw new Error("sync invoke failure");
      }
      return Promise.resolve({
        code: 0,
        stdout: JSON.stringify(makeBoardSnapshot()),
        stderr: "",
        timedOut: false,
      });
    };
    const { watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onError: (e) => errors.push(e),
    });

    await projector.start();
    await projector.reconcile();
    await projector.reconcile();

    expect(reconcileCalls).toBe(2);
    expect(errors).toHaveLength(2);
    expect(projector.getStats().reconcileCount).toBe(2);

    projector.stop();
    db.close();
  });

  it("synchronously throwing invoke does not wedge refresh single-flight", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    let boardCalls = 0;
    const invoke = (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status") {
        boardCalls += 1;
        if (boardCalls <= 2) {
          throw new Error("sync invoke failure");
        }
      }
      return Promise.resolve({
        code: 0,
        stdout: JSON.stringify(makeBoardSnapshot()),
        stderr: "",
        timedOut: false,
      });
    };
    const { watchSpawner } = createControlledWatchFactory();
    const projector = new Projector({
      db,
      invoke,
      watch: watchSpawner,
      cwd: home,
      onError: () => {},
    });

    await projector.start();
    await projector.refresh();
    await projector.refresh();

    expect(boardCalls).toBe(3);
    expect(db.getProjects()).toHaveLength(1);

    projector.stop();
    db.close();
  });

  it("stop() called inside the watch spawner leaves no poll or reconcile timers", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    const setIntervalSpy = vi.spyOn(globalThis, "setInterval");
    let projector!: Projector;
    try {
      const invoke = async (): Promise<ProjectorResult> => ({
        code: 0,
        stdout: JSON.stringify(makeBoardSnapshot()),
        stderr: "",
        timedOut: false,
      });
      const watchSpawner = (): WatchProcess => {
        projector.stop();
        return { result: new Promise<never>(() => {}), stop: () => {} };
      };
      projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
      await projector.start();
      await flushMicrotasks();

      expect(setIntervalSpy).not.toHaveBeenCalled();
    } finally {
      setIntervalSpy.mockRestore();
      projector?.stop();
      db.close();
    }
  });

  it("duplicate project ids in one snapshot are rejected instead of overwritten", () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    const base = makeBoardSnapshot();
    const first = base.projects[0];
    if (first === undefined) throw new Error("fixture has no project");
    const duplicate = { ...first, runs: [], cards: [] };

    expect(() => db.applySnapshot({ ...base, projects: [first, duplicate] })).toThrow(
      SnapshotValidationError,
    );
    expect(db.getProjects()).toHaveLength(1);
    expect(db.getCards().length).toBeGreaterThan(0);

    db.close();
  });

  it("drains queued watch/poll refreshes even when an earlier manual caller signal aborts (#77)", async () => {
    const home = makeTempHome();
    const db = new ProjectionDb(projectionDbPath(home));
    const initialSnap = makeBoardSnapshot();
    const watchSnap = makeBoardSnapshot({ cardState: "CANCELLED", desired: "aborted" });
    const firstPassStarted = Promise.withResolvers<void>();
    const releaseFirstPass = Promise.withResolvers<void>();
    let refreshNum = 0;

    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        refreshNum += 1;
        if (refreshNum === 1) {
          return { code: 0, stdout: JSON.stringify(initialSnap), stderr: "", timedOut: false };
        }
        if (refreshNum === 2) {
          firstPassStarted.resolve();
          await releaseFirstPass.promise;
          return { code: 0, stdout: JSON.stringify(initialSnap), stderr: "", timedOut: false };
        }
        return { code: 0, stdout: JSON.stringify(watchSnap), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const { watchSpawner, watches } = createControlledWatchFactory();
    const projector = new Projector({ db, invoke, watch: watchSpawner, cwd: home });
    try {
      await projector.start();
      const manualCtrl = new AbortController();
      const manualPromise = projector.refresh(undefined, manualCtrl.signal);
      await firstPassStarted.promise;

      watches[0]?.emitLine(JSON.stringify({ type: "run.aborted" }));
      manualCtrl.abort();
      releaseFirstPass.resolve();

      await manualPromise;
      await vi.waitFor(() => {
        expect(db.getCard("proj-alpha", "card:c-1")?.card_state).toBe("CANCELLED");
      });
    } finally {
      projector.stop();
      db.close();
    }
  });
});
