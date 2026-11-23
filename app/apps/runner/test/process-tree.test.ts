import { describe, expect, it, vi } from "vitest";
import { parsePsTable } from "../src/process/table";
import {
  type KillTreeOps,
  killTree,
  killTreeAndOrphans,
  type PosixProcessEntry,
  type ProcessEntry,
  parseProcessRows,
  type TreeCleanup,
  type TreeOps,
  treeIn,
} from "../src/process/tree";

/**
 * Finding what a process started (#412). On Windows a process keeps the pid of a parent that
 * exited, and pids are reused: processes naming a pid as their parent may have been started by
 * an earlier process that had it, and must never be killed with it.
 */

const row = (pid: number, ppid: number, startedAt: number | null): ProcessEntry => ({
  pid,
  ppid,
  startedAt,
});

/** A check's shell, pid 100, alive from 10 s to 20 s after the epoch; it has exited. */
const life = { startedAt: 10_000, endedAt: 20_000 };
const rows = [
  // An earlier process with pid 100 started these (a browser, a sync client); its pid was reused.
  row(200, 100, 5_000),
  row(201, 200, 6_000),
  // What the shell started, and what that started in turn.
  row(300, 100, 12_000),
  row(301, 300, 13_000),
  // An earlier process with pid 300 started this one.
  row(302, 300, 11_000),
  // A later process with pid 100 started this one, after the shell exited.
  row(400, 100, 25_000),
  // No start time to check.
  row(500, 100, null),
  // Reported a clock tick before the spawn time taken in Node.
  row(600, 100, 9_990),
];

describe("treeIn", () => {
  it("on Windows, follows a parent id only to processes started during the parent's life", () => {
    expect(treeIn(rows, 100, { checkStarts: true, root: life })).toEqual([300, 600, 301]);
  });

  it("takes a running root's start from the table, and finds nothing for an unknown one", () => {
    const running = [row(100, 1, 10_000), ...rows];
    expect(treeIn(running, 100, { checkStarts: true })).toEqual([300, 400, 301]);
    expect(treeIn(rows, 100, { checkStarts: true })).toEqual([]);
  });

  it.each(["POSIX", "CIM"])(
    "bounds every parent edge to its observation in a mixed %s inventory",
    (inventory) => {
      const root = row(100, 1, 10_000);
      const parent = {
        ...row(200, 100, 12_000),
        observedAt: inventory === "POSIX" ? 19_000 : undefined,
      };
      const genuine = row(300, 200, 18_000);
      const fromReusedParent = row(400, 200, 19_500);
      const snapshot = [root, parent, genuine, fromReusedParent];
      expect(
        treeIn(snapshot, root.pid, {
          checkStarts: true,
          root: { startedAt: 10_000, endedAt: 20_000 },
          observedAt: inventory === "POSIX" ? 20_000 : 19_000,
          slackMs: 0,
        }),
      ).toEqual([parent.pid, genuine.pid]);
    },
  );

  it("follows parent ids as they are where orphans get a new parent (POSIX)", () => {
    expect(treeIn(rows, 100, { checkStarts: false })).toEqual([
      200, 300, 400, 500, 600, 201, 301, 302,
    ]);
  });

  it("parses the table with or without start times", () => {
    expect(parseProcessRows("  10   1 1794586311875\r\n11 10\nbad\n")).toEqual([
      row(10, 1, 1794586311875),
      row(11, 10, null),
    ]);
  });
});

describe("killTreeAndOrphans on Windows", () => {
  const ops = (alive: boolean, killed: number[]): TreeOps => ({
    platform: "win32",
    table: async () => rows,
    isAlive: () => alive,
    now: () => 20_000,
    killTree: async () => {
      throw new Error("never taskkill /T on Windows");
    },
    killProcess: (pid) => killed.push(pid),
  });

  it("never kills a process an earlier owner of the pid started", async () => {
    const killed: number[] = [];
    await killTreeAndOrphans(100, life, { ops: ops(true, killed) });
    // The shell was seen exiting: its pid is no longer its own, so only what it started goes.
    expect(killed).toEqual([300, 600, 301]);
  });

  it("ends a running process first, then what it started before that", async () => {
    const killed: number[] = [];
    await killTreeAndOrphans(100, { startedAt: 10_000 }, { ops: ops(true, killed) });
    expect(killed).toEqual([100, 300, 600, 301]);
  });
});

describe("killTree on Windows", () => {
  const makeOps = (opts: {
    before: ProcessEntry[];
    after?: ProcessEntry[];
    alive?: Set<number>;
    now?: number;
    killed?: number[];
  }): KillTreeOps => {
    const alive = opts.alive ?? new Set(opts.before.map((r) => r.pid));
    const killed = opts.killed ?? [];
    let tableCalls = 0;
    return {
      platform: "win32",
      isAlive: (pid) => alive.has(pid),
      isGroupAlive: () => false,
      now: () => opts.now ?? 20_000,
      sleep: async () => {},
      windowsTable: async () => {
        tableCalls += 1;
        return tableCalls === 1 ? opts.before : (opts.after ?? opts.before);
      },
      posixTable: async () => [],
      terminateWindowsProcess: async ({ pid }) => {
        killed.push(pid);
        alive.delete(pid);
        return opts.now ?? 20_000;
      },
      signal: () => {},
    };
  };

  it("kills verified root and descendants while sparing earlier-generation and post-exit PIDs", async () => {
    const before: ProcessEntry[] = [
      row(100, 1, 10_000),
      row(200, 100, 5_000),
      row(201, 200, 6_000),
      row(300, 100, 12_000),
      row(301, 300, 13_000),
      row(302, 300, 11_000),
      row(400, 100, 25_000),
      row(500, 100, null),
    ];
    const killed: number[] = [];
    await killTree(100, 2_000, (rootAlive, startedAt) => !rootAlive || startedAt === 10_000, {
      ops: makeOps({ before, now: 20_000, killed }),
    });
    expect(killed).toEqual([100, 300, 301]);
  });

  it("does nothing when verify rejects the root identity before killing", async () => {
    const before: ProcessEntry[] = [row(100, 1, 10_000), row(300, 100, 12_000)];
    const killed: number[] = [];
    await killTree(100, 2_000, () => false, {
      ops: makeOps({ before, killed }),
    });
    expect(killed).toEqual([]);
  });

  it("stops before killing descendants when verify rejects after killing root", async () => {
    const before: ProcessEntry[] = [row(100, 1, 10_000), row(300, 100, 12_000)];
    const killed: number[] = [];
    let checks = 0;
    await killTree(
      100,
      2_000,
      () => {
        checks += 1;
        return checks === 1;
      },
      { ops: makeOps({ before, killed }) },
    );
    expect(killed).toEqual([100]);
  });

  it("does not signal a reused child PID when the post-kill table cannot be read", async () => {
    let childStart = 12_000;
    const before = [row(100, 1, 10_000), row(300, 100, childStart)];
    const alive = new Set([100, 300]);
    const killed: number[] = [];
    const ops = makeOps({ before, alive, killed });
    let read = 0;
    ops.windowsTable = async () => {
      if (read++ === 0) return before;
      expect(alive.has(100)).toBe(false);
      childStart = 21_000;
      throw new Error("process table unavailable");
    };
    await killTree(100, 0, undefined, { ops });
    expect(childStart).toBe(21_000);
    expect(alive.has(300)).toBe(true);
    expect(killed).toEqual([100]);
  });

  it("retains children found during the final CIM lookup and until verified root exit", async () => {
    const root = row(100, 1, 10_000);
    const older = row(300, root.pid, 12_000);
    const late = row(300, root.pid, 20_010);
    const last = row(301, root.pid, 20_030);
    const unrelated = row(400, root.pid, 20_100);
    const killed: number[] = [];
    let rows = [root, older];
    let now = 20_000;
    let failInventory = true;
    let saved: TreeCleanup | undefined;
    const ops: KillTreeOps = {
      ...makeOps({ before: [] }),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      isAlive: (pid) => rows.some((entry) => entry.pid === pid),
      windowsTable: async () => {
        if (killed.length && failInventory) {
          failInventory = false;
          throw new Error("CIM unavailable");
        }
        return rows;
      },
      signalTable: async () => {
        now += 20;
        rows = [root, late];
        return rows;
      },
      terminateWindowsProcess: async (target) => {
        killed.push(target.pid);
        if (target.pid === root.pid) {
          now += 20;
          rows = [late, last, unrelated];
        } else {
          rows = rows.filter((entry) => entry.pid !== target.pid);
        }
        return now;
      },
    };
    const stop = () =>
      killTree(root.pid, 0, undefined, {
        ops,
        waitForTreeMs: 5_000,
        cleanup: {
          previous: saved,
          save: (state: TreeCleanup) => {
            saved = state;
          },
        },
      });

    expect(await stop()).toBe(false);
    expect(saved?.known.map((entry) => entry.startedAt)).toEqual([
      root.startedAt,
      older.startedAt,
      late.startedAt,
    ]);
    expect(saved?.rootEndedAt).toBe(20_040);
    expect(killed).toEqual([root.pid]);
    now = unrelated.startedAt ?? now;
    expect(await stop()).toBeUndefined();
    expect(killed).toEqual([root.pid, late.pid, last.pid]);
    expect(rows).toEqual([unrelated]);
  });

  it("never persists new descendants from a mixed CIM inventory before the root is rechecked", async () => {
    const exactRow = (pid: number, ppid: number, offset: number): ProcessEntry => ({
      ...row(pid, ppid, 1_700_000_000_000 + offset),
      windowsCreationTime: String(133444736000000000n + BigInt(offset) * 10_000n),
    });
    const root = exactRow(100, 1, 0);
    const known = exactRow(300, root.pid, 1_000);
    const replacement = exactRow(root.pid, 1, 3_000);
    const unrelated = exactRow(301, replacement.pid, 3_500);
    let now = 1_700_000_004_000;
    let elapsed = 0;
    let inventory = [root, known];
    let saved: TreeCleanup | undefined;
    const windowsTable = vi.fn(async () => inventory);
    const terminateWindowsProcess = vi.fn(async (target: ProcessEntry) => {
      if (target.pid === root.pid) throw new Error("Windows process operation timed out");
      inventory = inventory.filter((entry) => entry.pid !== target.pid);
      return now;
    });
    const ops: KillTreeOps = {
      ...makeOps({ before: [] }),
      now: () => now,
      windowsNow: () => elapsed,
      isAlive: (pid) => inventory.some((entry) => entry.pid === pid),
      sleep: async (ms) => {
        elapsed += ms;
      },
      windowsTable,
      signalTable: async () => inventory,
      terminateWindowsProcess,
    };
    const stop = () =>
      killTree(root.pid, 0, undefined, {
        ops,
        waitForTreeMs: 5_000,
        verifiedRoot: root,
        cleanup: {
          previous: saved,
          save: (state: TreeCleanup) => {
            saved = state;
          },
        },
      });

    expect(await stop()).toBe(false);
    expect(saved?.windowsRootTerminationRequested).toBe(true);
    now += 20_000;
    windowsTable.mockImplementationOnce(async () => {
      now -= 19_000;
      inventory = [replacement, known, unrelated];
      return [root, known, unrelated];
    });
    expect(await stop()).toBe(false);
    expect(saved?.known.map((entry) => entry.pid)).toEqual([root.pid, known.pid]);

    expect(await stop()).toBeUndefined();
    expect(terminateWindowsProcess.mock.calls.map(([entry]) => entry.pid)).toEqual([
      root.pid,
      known.pid,
    ]);
    expect(inventory).toEqual([replacement, unrelated]);
  });

  it.each([
    { overdue: "initial CIM", signals: [], reads: 1, finalReads: 0 },
    { overdue: "final root CIM", signals: [], reads: 1, finalReads: 1 },
    { overdue: "root handle", signals: [100], reads: 1, finalReads: 1 },
    { overdue: "first child handle", signals: [100, 300], reads: 2, finalReads: 1 },
    {
      overdue: "first child handle with a wall clock rollback",
      signals: [100, 300],
      reads: 2,
      finalReads: 1,
    },
    { overdue: "cleanup CIM", signals: [100, 300, 301], reads: 3, finalReads: 1 },
  ])("refuses forced shutdown when $overdue exhausts the deadline", async (test) => {
    const root = row(100, 1, 10_000);
    const deadline = 25_000;
    let now = 20_000;
    let wallClockAdjustment = 0;
    let inventory = [root, row(300, root.pid, 11_000), row(301, root.pid, 12_000)];
    let read = 0;
    const windowsTable = vi.fn(async (budget: number) => {
      expect(budget).toBe(deadline);
      read += 1;
      if (
        (read === 1 && test.overdue === "initial CIM") ||
        (read === 3 && test.overdue === "cleanup CIM")
      )
        now = deadline;
      return inventory;
    });
    const signalTable = vi.fn(async (pids: readonly number[], budget?: number) => {
      expect(pids).toEqual([root.pid]);
      expect(budget).toBe(deadline);
      if (test.overdue === "final root CIM") now = deadline;
      return inventory;
    });
    const terminateWindowsProcess = vi.fn(async (target: ProcessEntry, budget: number) => {
      expect(budget).toBe(deadline);
      expect(now).toBeLessThan(deadline);
      inventory = inventory.filter((row) => row.pid !== target.pid);
      if (
        (target.pid === root.pid && test.overdue === "root handle") ||
        (target.pid === 300 && test.overdue.startsWith("first child handle"))
      )
        now = deadline + 1;
      if (target.pid === 300 && test.overdue.endsWith("wall clock rollback"))
        wallClockAdjustment = -4_000;
      return now;
    });
    const ops: KillTreeOps = {
      ...makeOps({ before: [] }),
      now: () => now + wallClockAdjustment,
      windowsNow: () => now,
      isAlive: (pid) => inventory.some((row) => row.pid === pid),
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable,
      signalTable,
      terminateWindowsProcess,
    };
    expect(
      await killTree(root.pid, 0, undefined, {
        ops,
        waitForTreeMs: 5_000,
        verifiedRoot: root,
      }),
    ).toBe(false);
    expect(terminateWindowsProcess.mock.calls.map(([target]) => target.pid)).toEqual(test.signals);
    expect(windowsTable).toHaveBeenCalledTimes(test.reads);
    expect(signalTable).toHaveBeenCalledTimes(test.finalReads);
  });

  it("sleeps only until the forced deadline and does not query CIM again at expiry", async () => {
    const root = row(100, 1, 10_000);
    let now = 20_000;
    let inventory = [root];
    const windowsTable = vi.fn(async () => inventory);
    const sleep = vi.fn(async (ms: number) => {
      now += ms;
    });
    const ops: KillTreeOps = {
      ...makeOps({ before: [] }),
      now: () => now,
      isAlive: (pid) => pid === 300 || inventory.some((row) => row.pid === pid),
      windowsTable,
      sleep,
      terminateWindowsProcess: async () => {
        now += 4_980;
        inventory = [row(300, root.pid, null)];
        return now;
      },
    };
    expect(await killTree(root.pid, 0, undefined, { ops, waitForTreeMs: 5_000 })).toBe(false);
    expect(sleep).toHaveBeenCalledExactlyOnceWith(20);
    expect(windowsTable).toHaveBeenCalledTimes(2);
    expect(now).toBe(25_000);
  });

  it("refuses completion while an unverified child is alive but missing from CIM", async () => {
    const root = row(100, 1, 10_000);
    const child = row(300, root.pid, null);
    const alive = new Set([root.pid, child.pid]);
    const killed: number[] = [];
    const ops = makeOps({ before: [root, child], alive, killed });
    let now = 20_000;
    let reads = 0;
    ops.now = () => now;
    ops.sleep = async (ms) => {
      now += ms;
    };
    ops.windowsTable = async () => (reads++ === 0 ? [root, child] : []);

    expect(await killTree(root.pid, 0, undefined, { ops, waitForTreeMs: 500 })).toBe(false);
    expect(killed).toEqual([root.pid]);
    expect(alive.has(child.pid)).toBe(true);
  });

  it("does not adopt the new child of a PID recycled during a mixed CIM lookup", async () => {
    const root = row(100, 1, 10_000);
    const parent = row(300, root.pid, 12_000);
    const unrelated = row(301, parent.pid, 20_020);
    const ops = makeOps({ before: [root, parent] });
    let now = 20_000;
    let inventory = [root, parent];
    const terminated: number[] = [];
    ops.now = () => now;
    ops.isAlive = (pid) => inventory.some((entry) => entry.pid === pid);
    ops.windowsTable = async () => {
      if (!terminated.length) return inventory;
      now += 30;
      inventory = [parent, unrelated];
      return inventory;
    };
    ops.terminateWindowsProcess = async (target) => {
      if (target.pid === parent.pid) return null;
      terminated.push(target.pid);
      return now;
    };
    await killTree(root.pid, 0, (alive, startedAt) => !alive || startedAt === root.startedAt, {
      ops,
    });
    expect(terminated).toEqual([root.pid]);
  });
});

describe("killTree on POSIX", () => {
  it("does not trust a Linux PID recycled in the same start tick into a different session", async () => {
    const root = {
      pid: 100,
      ppid: 1,
      startedAt: 10_000,
      pgid: 100,
      sessionId: "100",
      sessionLeader: true,
      processInstance: "boot:device:1000",
    };
    const child = {
      pid: 300,
      ppid: root.pid,
      startedAt: 11_000,
      pgid: root.pid,
      sessionId: root.sessionId,
      processInstance: "boot:device:1001",
    };
    const reused = {
      ...child,
      ppid: 1,
      pgid: child.pid,
      sessionId: String(child.pid),
      processInstance: "boot:device:1002",
    };
    const signals: number[] = [];
    const ops: KillTreeOps = {
      platform: "linux",
      isAlive: (pid) => pid === child.pid,
      isGroupAlive: () => false,
      now: () => 12_000,
      sleep: async () => {},
      windowsTable: async () => [],
      posixTable: async () => [reused],
      signal: (pid) => {
        signals.push(pid);
      },
    };
    expect(
      await killTree(root.pid, 0, undefined, {
        ops,
        waitForTreeMs: 0,
        cleanup: {
          previous: { root, known: [root, child], rootObservedAt: 12_000 },
          save: () => {},
        },
      }),
    ).toBe(false);
    expect(signals).toEqual([]);
  });

  it.each(["exited", "changed session", "missing session"])(
    "does not extend a verified session from an anchor with %s identity",
    async (state) => {
      const root = {
        pid: 100,
        ppid: 1,
        startedAt: 10_000,
        pgid: 100,
        sessionId: "100",
        sessionLeader: true,
      };
      const anchor = { pid: 200, ppid: 1, startedAt: 12_000, pgid: 200, sessionId: "100" };
      const unrelated = { pid: 300, ppid: 1, startedAt: 30_000, pgid: 300, sessionId: "100" };
      const current = {
        ...anchor,
        sessionId: state === "exited" ? "100" : state === "changed session" ? "200" : null,
        observedAt: 25_000,
      };
      let now = 40_000;
      const signals: Array<[number, NodeJS.Signals]> = [];
      const ops: KillTreeOps = {
        platform: "darwin",
        isAlive: (pid) => pid === unrelated.pid || (pid === anchor.pid && state !== "exited"),
        isGroupAlive: () => false,
        now: () => now,
        sleep: async (ms) => {
          now += ms;
        },
        windowsTable: async () => [],
        posixTable: async () => [current, unrelated],
        signal: (pid, signal) => signals.push([pid, signal]),
      };
      expect(
        await killTree(root.pid, 0, undefined, {
          ops,
          waitForTreeMs: 500,
          cleanup: {
            previous: { root, known: [root, anchor], rootObservedAt: 20_000 },
            save: () => {},
          },
        }),
      ).toBe(false);
      expect(signals).toEqual([]);
    },
  );

  it("rechecks the runner before signaling a group from an older inventory", async () => {
    const root = {
      pid: 100,
      ppid: 1,
      startedAt: 10_000,
      pgid: 100,
      sessionId: "100",
      sessionLeader: true,
      observedAt: 20_000,
    };
    const unrelated = { pid: 300, ppid: 1, startedAt: 20_002, pgid: 100, sessionId: "100" };
    const signals: Array<[number, NodeJS.Signals]> = [];
    let now = 19_000;
    let inventory: PosixProcessEntry[] = [root, unrelated];
    let saved: TreeCleanup | undefined;
    const ops: KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => inventory.some((entry) => entry.pid === pid),
      isGroupAlive: (pgid) => inventory.some((entry) => entry.pgid === pgid),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => {
        now = Math.max(now, 20_005);
        return inventory;
      },
      signalTable: async () => [{ ...root, startedAt: 20_001 }],
      signal: (pid, signal) => signals.push([pid, signal]),
    };
    const tryCleanup = () =>
      killTree(root.pid, 0, undefined, {
        ops,
        waitForTreeMs: 500,
        cleanup: {
          previous: saved,
          save: (state: TreeCleanup) => {
            saved = state;
          },
        },
      });
    expect(await tryCleanup()).toBe(false);
    expect(saved?.rootObservedAt).toBe(root.observedAt);
    inventory = [unrelated];
    expect(await tryCleanup()).toBe(false);
    expect(signals).toEqual([]);
  });

  it.each(["SIGTERM", "SIGKILL"] as const)(
    "spares a child PID recycled before the %s signal inventory",
    async (stage) => {
      const root = {
        pid: 100,
        ppid: 1,
        startedAt: 10_000,
        pgid: 100,
        sessionId: "100",
        sessionLeader: true,
      };
      const child = { pid: 200, ppid: 100, startedAt: 12_000, pgid: 200, sessionId: "100" };
      const replacement = { ...child, ppid: 1, startedAt: 25_000, sessionId: "200" };
      const signals: Array<[number, NodeJS.Signals]> = [];
      let now = 20_000;
      let rows: PosixProcessEntry[] = [root, child];
      const ops: KillTreeOps = {
        platform: "darwin",
        isAlive: (pid) => rows.some((row) => row.pid === pid),
        isGroupAlive: (pgid) => rows.some((row) => row.pgid === pgid),
        now: () => now,
        sleep: async (ms) => {
          now += ms;
        },
        windowsTable: async () => [],
        posixTable: async () => rows,
        signalTable: async () => {
          if ((signals.length === 0) === (stage === "SIGTERM")) {
            rows = rows.map((row) => (row.pid === child.pid ? replacement : row));
          }
          return rows;
        },
        signal: (pid, signal) => {
          signals.push([pid, signal]);
          if (pid === -root.pid) rows = rows.filter((row) => row.pid !== root.pid);
        },
      };
      expect(await killTree(root.pid, 0, undefined, { ops, waitForTreeMs: 500 })).toBeUndefined();
      expect(signals).toEqual(
        stage === "SIGTERM"
          ? [[-root.pid, "SIGTERM"]]
          : [
              [-root.pid, "SIGTERM"],
              [child.pid, "SIGTERM"],
            ],
      );
      expect(rows).toEqual([replacement]);
    },
  );

  it.each([false, true])(
    "resumes after an inventory failure with a surviving session anchor: %s",
    async (withAnchor) => {
      const root = {
        pid: 100,
        ppid: 1,
        startedAt: 10_000,
        pgid: 100,
        sessionId: "100",
        sessionLeader: true,
      };
      const anchor = { pid: 200, ppid: 1, startedAt: 12_000, pgid: 200, sessionId: "100" };
      const late = { pid: 300, ppid: 1, startedAt: 20_005, pgid: 300, sessionId: "100" };
      const unrelated = { ...late, pid: 400, pgid: 400, sessionId: "400" };
      const unproven = { ...late, pid: 500, pgid: 500, startedAt: 30_000 };
      const signals: Array<[number, NodeJS.Signals]> = [];
      let rows: PosixProcessEntry[] = withAnchor ? [root, anchor, unrelated] : [root, unrelated];
      let now = 20_000;
      let failedRead = false;
      let saved: TreeCleanup | undefined;
      const ops: KillTreeOps = {
        platform: "darwin",
        isAlive: (pid) => rows.some((entry) => entry.pid === pid),
        isGroupAlive: (pgid) => rows.some((entry) => entry.pgid === pgid),
        now: () => now,
        sleep: async (ms) => {
          now += ms;
        },
        windowsTable: async () => [],
        posixTable: async () => {
          if (signals.length === 0 && !withAnchor) {
            now = late.startedAt;
            return [{ ...root, observedAt: now }, unrelated];
          }
          if (signals.length > 0 && !failedRead) {
            failedRead = true;
            throw new Error("process table unavailable");
          }
          return rows;
        },
        signal: (pid, signal) => {
          signals.push([pid, signal]);
          if (pid === -root.pid && signal === "SIGTERM") {
            rows = withAnchor
              ? [{ ...anchor, ppid: 1, pgid: 201 }, late, unrelated]
              : [late, unrelated];
          }
          if (signal === "SIGKILL") {
            rows = rows.filter((entry) => entry.pid !== pid);
            if (!withAnchor) rows.push(unproven);
          }
        },
      };
      const tryCleanup = () =>
        killTree(root.pid, 0, undefined, {
          ops,
          waitForTreeMs: 500,
          cleanup: {
            previous: saved,
            save: (state: TreeCleanup) => {
              saved = state;
            },
          },
        });

      expect(await tryCleanup()).toBe(false);
      expect(saved?.known.map((entry) => entry.pid)).toEqual(withAnchor ? [100, 200] : [100]);
      now = 40_000;
      expect(await tryCleanup()).toBe(withAnchor ? undefined : false);
      expect(signals.filter(([, signal]) => signal === "SIGKILL")).toEqual(
        withAnchor
          ? [
              [200, "SIGKILL"],
              [300, "SIGKILL"],
            ]
          : [[300, "SIGKILL"]],
      );
      expect(rows).toEqual(withAnchor ? [unrelated] : [unrelated, unproven]);
    },
  );
  it("binds Darwin command lines to a stable precise start on both sides of ps", () => {
    const stamp = "Sat Nov 21 10:00:05 2026";
    const first = Date.parse(stamp) + 0.125;
    const before = [row(100, 1, first)];
    const output = `100 1 ${stamp} node runner.js --home /test`;
    expect(parsePsTable(output, { before, after: before })[0]?.startedAt).toBe(first);
    expect(
      parsePsTable(output, { before, after: [row(100, 1, first + 0.25)] })[0]?.startedAt,
    ).toBeNull();
    expect(parsePsTable(output, { before, after: [] })[0]?.startedAt).toBeNull();
  });

  it.each([
    { survivorStartedAt: 12_000, escalated: [300] },
    { survivorStartedAt: 16_000, escalated: [] },
  ])(
    "checks the original group membership when its leader has exited ($survivorStartedAt)",
    async ({ survivorStartedAt, escalated }) => {
      const signaled: Array<{ target: number; signal: NodeJS.Signals }> = [];
      const root = {
        pid: 100,
        ppid: 1,
        pgid: 100,
        sessionId: "100",
        sessionLeader: true,
        startedAt: 10_000,
      };
      const child = { pid: 300, ppid: 100, pgid: 100, sessionId: "100", startedAt: 12_000 };
      let now = 0;
      const ops: KillTreeOps = {
        platform: "linux",
        isAlive: (pid) => pid !== 100 || now === 0,
        isGroupAlive: () => true,
        now: () => now,
        sleep: async (ms) => {
          now += ms;
        },
        windowsTable: async () => [],
        posixTable: async () =>
          now === 0
            ? [root, child]
            : [
                { ...child, ppid: 1, startedAt: survivorStartedAt },
                { ...child, pid: 400, ppid: 1, startedAt: 17_000 },
              ],
        signal: (target, signal) => signaled.push({ target, signal }),
      };
      await killTree(100, 50, undefined, { ops });
      expect(
        signaled.filter(({ signal }) => signal === "SIGTERM").map(({ target }) => target),
      ).toEqual([-100]);
      expect(
        signaled.filter(({ signal }) => signal === "SIGKILL").map(({ target }) => target),
      ).toEqual(escalated);
    },
  );

  it("does not signal -pid when the target is not a process group leader", async () => {
    const signaled: Array<{ target: number; signal: NodeJS.Signals }> = [];
    const alive = new Set([100, 300]);
    const rows: PosixProcessEntry[] = [
      { pid: 100, ppid: 1, pgid: 99, startedAt: 10_000 },
      { pid: 300, ppid: 100, pgid: 300, startedAt: 12_000 },
    ];
    let now = 1_000;
    const ops: KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => alive.has(pid),
      isGroupAlive: () => false,
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => rows,
      signal: (target, signal) => {
        signaled.push({ target, signal });
        if (signal === "SIGKILL") alive.delete(target);
      },
    };
    await killTree(100, 50, undefined, { ops });
    expect(signaled.some((entry) => entry.target === -100)).toBe(false);
    expect(signaled).toEqual([
      { target: 100, signal: "SIGTERM" },
      { target: 300, signal: "SIGTERM" },
      { target: 100, signal: "SIGKILL" },
      { target: 300, signal: "SIGKILL" },
    ]);
  });

  it.each([false, true])(
    "spares a pipeline sibling even if it appears during escalation (%s)",
    async (initiallyPresent) => {
      const rows = [
        { pid: 100, ppid: 90, pgid: 100, sessionId: "90", startedAt: 10_000 },
        { pid: 101, ppid: 90, pgid: 100, sessionId: "90", startedAt: 10_000 },
        { pid: 300, ppid: 100, pgid: 100, sessionId: "90", startedAt: 12_000 },
      ];
      const signals: Array<[number, NodeJS.Signals]> = [];
      let snapshots = 0;
      const ops: KillTreeOps = {
        platform: "linux",
        isAlive: () => true,
        isGroupAlive: () => true,
        now: () => 0,
        sleep: async () => {},
        windowsTable: async () => [],
        posixTable: async () =>
          snapshots++ === 0 && !initiallyPresent ? rows.filter(({ pid }) => pid !== 101) : rows,
        signal: (pid, signal) => signals.push([pid, signal]),
      };
      await killTree(100, 0, undefined, { ops });
      expect(signals).toEqual([
        [100, "SIGTERM"],
        [300, "SIGTERM"],
        [100, "SIGKILL"],
        [300, "SIGKILL"],
      ]);
    },
  );

  it("signals -pid for group leaders and skips descendants whose PID was reused before SIGKILL", async () => {
    const signaled: Array<{ target: number; signal: NodeJS.Signals }> = [];
    const alive = new Set([100, 300, 301]);
    const before: PosixProcessEntry[] = [
      { pid: 100, ppid: 1, pgid: 100, sessionId: "abc", sessionLeader: true, startedAt: 10_000 },
      { pid: 300, ppid: 100, pgid: 100, sessionId: "abc", startedAt: 12_000 },
      { pid: 301, ppid: 100, pgid: 100, sessionId: "abc", startedAt: 12_500 },
    ];
    const after: PosixProcessEntry[] = [
      { pid: 100, ppid: 1, pgid: 100, sessionId: "abc", sessionLeader: true, startedAt: 10_000 },
      { pid: 300, ppid: 1, pgid: 500, startedAt: 19_000 },
      { pid: 301, ppid: 100, pgid: 100, sessionId: "abc", startedAt: 12_500 },
    ];
    let now = 1_000;
    let reads = 0;
    const ops: KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => alive.has(pid),
      isGroupAlive: () => true,
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => {
        reads += 1;
        return reads === 1 ? before : after;
      },
      signal: (target, signal) => {
        signaled.push({ target, signal });
      },
    };
    await killTree(100, 50, undefined, { ops });
    expect(signaled).toEqual([
      { target: -100, signal: "SIGTERM" },
      { target: -100, signal: "SIGKILL" },
    ]);
  });

  it.each([false, true])(
    "rejects same-second Darwin PID reuse (before first signal: %s)",
    async (initialReuse) => {
      const signaled: Array<{ target: number; signal: NodeJS.Signals }> = [];
      const alive = new Set([100, 300]);
      const before: PosixProcessEntry[] = [
        { pid: 100, ppid: 1, pgid: 100, startedAt: 10_000.001 },
        { pid: 300, ppid: 100, pgid: 100, startedAt: 12_000 },
      ];
      const after: PosixProcessEntry[] = [
        { pid: 100, ppid: 1, pgid: 100, startedAt: 10_000.002 },
        { pid: 300, ppid: 1, pgid: 300, startedAt: 12_000 },
      ];
      let now = 1_000;
      let reads = 0;
      const ops: KillTreeOps = {
        platform: "darwin",
        isAlive: (pid) => alive.has(pid),
        isGroupAlive: () => false,
        now: () => now,
        sleep: async (ms) => {
          now += ms;
        },
        windowsTable: async () => [],
        posixTable: async () => {
          reads += 1;
          return reads === 1 && !initialReuse ? before : after;
        },
        signal: (target, signal) => {
          signaled.push({ target, signal });
        },
      };
      await killTree(100, 50, (alive, startedAt) => alive && startedAt === before[0]?.startedAt, {
        ops,
      });
      expect(signaled).toEqual(
        initialReuse
          ? []
          : [
              { target: 100, signal: "SIGTERM" },
              { target: 300, signal: "SIGTERM" },
            ],
      );
    },
  );

  it("does not report an unverified surviving group as stopped", async () => {
    const root = {
      pid: 100,
      ppid: 1,
      startedAt: 10_000,
      pgid: 100,
      sessionId: "100",
      sessionLeader: true,
    };
    const signals: Array<[number, NodeJS.Signals]> = [];
    const ops: KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => pid !== 100 || signals.length === 0,
      isGroupAlive: () => true,
      now: () => 0,
      sleep: async () => {},
      windowsTable: async () => [],
      posixTable: async () =>
        signals.length === 0
          ? [root]
          : [{ pid: 300, ppid: 1, startedAt: null, pgid: 100, sessionId: "100" }],
      signal: (pid, signal) => signals.push([pid, signal]),
    };
    expect(await killTree(100, 0, undefined, { ops, waitForTreeMs: 0 })).toBe(false);
    expect(signals).toEqual([[-100, "SIGTERM"]]);
  });

  it.each([100, 300])("cleans the only surviving session member in group %s", async (pgid) => {
    const root = {
      pid: 100,
      ppid: 1,
      pgid: 100,
      startedAt: 10_000,
      sessionId: "100",
      sessionLeader: true,
    };
    const child = { pid: 300, ppid: 1, pgid, startedAt: 20_000, sessionId: "100" };
    const other = { ...child, pid: 400, pgid: 400, sessionId: "400" };
    const signals: Array<[number, NodeJS.Signals]> = [];
    let current: PosixProcessEntry[] = [root, other];
    let now = 20_000;
    const ops: KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => current.some((row) => row.pid === pid),
      isGroupAlive: (group) => current.some((row) => row.pgid === group),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => current,
      signal: (pid, signal) => {
        signals.push([pid, signal]);
        current = signal === "SIGTERM" ? [child, other] : [other];
      },
    };
    expect(await killTree(root.pid, 0, undefined, { ops, waitForTreeMs: 500 })).toBeUndefined();
    expect(signals).toEqual([
      [-root.pid, "SIGTERM"],
      [child.pid, "SIGKILL"],
    ]);
    expect(current).toEqual([other]);
  });

  it("does not kill an unverified session member after a gap in observing the leader", async () => {
    const root = {
      pid: 100,
      ppid: 1,
      pgid: 100,
      startedAt: 10_000,
      sessionId: "100",
      sessionLeader: true,
    };
    const afterGap = { pid: 300, ppid: 1, pgid: 100, startedAt: 20_000, sessionId: "100" };
    const signals: Array<[number, NodeJS.Signals]> = [];
    let now = 25_000;
    const ops: KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => pid === afterGap.pid,
      isGroupAlive: () => true,
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => [afterGap],
      signal: (pid, signal) => signals.push([pid, signal]),
    };
    const cleanup = {
      previous: { root, known: [root], rootObservedAt: 15_000 },
      save: () => {},
    };
    expect(await killTree(root.pid, 0, undefined, { ops, waitForTreeMs: 500, cleanup })).toBe(
      false,
    );
    expect(signals).toEqual([]);
  });

  it.each([100, 400])(
    "waits for a newly verified child in group %s after the runner exits",
    async (pgid) => {
      const root = {
        pid: 100,
        ppid: 1,
        pgid: 100,
        startedAt: 10_000,
        sessionId: "100",
        sessionLeader: true,
      };
      const anchor = { pid: 300, ppid: 100, pgid: 100, startedAt: 12_000, sessionId: "100" };
      const child = {
        pid: 400,
        ppid: pgid === 100 ? 1 : anchor.pid,
        pgid,
        startedAt: 20_000,
        sessionId: "100",
      };
      const other = { ...child, pid: 500, ppid: 1, pgid: 500, sessionId: "500" };
      const signals: Array<[number, NodeJS.Signals]> = [];
      let current = [root, anchor, other];
      let now = 20_000;
      const ops: KillTreeOps = {
        platform: "darwin",
        isAlive: (pid) => current.some((row) => row.pid === pid),
        isGroupAlive: (pgid) => current.some((row) => row.pgid === pgid),
        now: () => now,
        sleep: async (ms) => {
          now += ms;
          if (signals.some(([id, signal]) => id === child.pid && signal === "SIGKILL")) {
            current = current.filter((row) => row.pid !== child.pid);
          }
        },
        windowsTable: async () => [],
        posixTable: async () => current,
        signal: (pid, signal) => {
          signals.push([pid, signal]);
          if (pid === -100) current = [{ ...anchor, ppid: 1 }, child, other];
          if (pid === anchor.pid) current = [{ ...child, ppid: 1 }, other];
        },
      };
      expect(await killTree(100, 1_000, undefined, { ops, waitForTreeMs: 1_000 })).toBeUndefined();
      expect(signals).toEqual([
        [-100, "SIGTERM"],
        [300, "SIGKILL"],
        [400, "SIGKILL"],
      ]);
      expect(current).toEqual([other]);
      expect(now).toBe(21_250);
    },
  );
});

describe("killTreeAndOrphans on POSIX", () => {
  const leader: PosixProcessEntry = {
    pid: 100,
    ppid: 20,
    pgid: 100,
    sessionId: "100",
    sessionLeader: true,
    startedAt: 9_900,
  };
  const child: PosixProcessEntry = {
    pid: 300,
    ppid: 100,
    pgid: 100,
    sessionId: "100",
    startedAt: 12_000,
  };
  const owned = { startedAt: 10_000, posixIdentity: leader };

  function fakeTree(
    snapshots: PosixProcessEntry[][],
    outer: PosixProcessEntry[] | null = snapshots[0] ?? [],
  ) {
    const signals: Array<[number, NodeJS.Signals]> = [];
    const live = new Set((snapshots[0] ?? []).map(({ pid }) => pid));
    let index = 0;
    let now = 20_000;
    const internal: KillTreeOps = {
      platform: "linux",
      isAlive: (pid) => live.has(pid),
      isGroupAlive: () => live.has(100) || live.has(300),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => {
        const current = snapshots[Math.min(index++, snapshots.length - 1)] ?? [];
        live.clear();
        for (const { pid } of current) live.add(pid);
        return current;
      },
      signal: (pid, name) => {
        signals.push([pid, name]);
        if (name === "SIGKILL") live.delete(pid);
      },
    };
    const ops: TreeOps = {
      platform: internal.platform,
      table: async () => {
        if (outer === null) throw new Error("Process table unavailable");
        return outer;
      },
      isAlive: internal.isAlive,
      now: internal.now,
      killProcess: (pid) => {
        throw new Error(`Unexpected PID-only termination of ${pid}`);
      },
      killTree: (pid, graceMs, verify) => killTree(pid, graceMs, verify, { ops: internal }),
    };
    return { ops, signals };
  }

  it.each([false, true])(
    "rejects a reused leader started within one second of spawn (outer table unavailable: %s)",
    async (tableUnavailable) => {
      const reused = [{ ...leader, startedAt: 10_500 }, child];
      const { ops, signals } = fakeTree([reused], tableUnavailable ? null : reused);
      await killTreeAndOrphans(100, owned, { graceMs: 0, ops });
      expect(signals).toEqual([]);
    },
  );

  it("rejects the same reported start time from another parent or process group", async () => {
    for (const reused of [
      { ...leader, ppid: 1 },
      { ...leader, sessionId: "other" },
    ]) {
      const { ops, signals } = fakeTree([[reused, child]], null);
      await killTreeAndOrphans(100, owned, { graceMs: 0, ops });
      expect(signals).toEqual([]);
    }
  });

  it("does not use spawn time alone when the child's OS identity was unavailable", async () => {
    const { ops, signals } = fakeTree([[leader, child]]);
    await killTreeAndOrphans(100, { startedAt: owned.startedAt }, { graceMs: 0, ops });
    expect(signals).toEqual([]);
  });

  it("signals the confirmed spawned leader even when its OS start predates the spawn timestamp", async () => {
    const { ops, signals } = fakeTree([[leader]], null);
    await killTreeAndOrphans(100, owned, { graceMs: 0, ops });
    expect(signals).toEqual([
      [-100, "SIGTERM"],
      [-100, "SIGKILL"],
    ]);
  });

  it("does not signal the group after its own leader exits, even with a verified survivor", async () => {
    const orphan = { ...child, ppid: 1 };
    const stranger = { ...orphan, pid: 400, startedAt: 12_100 };
    const { ops, signals } = fakeTree([
      [leader, child],
      [orphan, stranger],
    ]);
    await killTreeAndOrphans(100, owned, { graceMs: 0, ops });
    expect(signals).toContainEqual([-100, "SIGTERM"]);
    expect(signals).toContainEqual([300, "SIGKILL"]);
    expect(signals).not.toContainEqual([-100, "SIGKILL"]);
    expect(signals.some(([pid]) => pid === 400)).toBe(false);
  });

  it("does not escalate to a verified leader's group when an original member PID is reused", async () => {
    const reusedChild = { ...child, startedAt: 12_500 };
    const { ops, signals } = fakeTree([
      [leader, child],
      [leader, reusedChild],
    ]);
    await killTreeAndOrphans(100, owned, { graceMs: 0, ops });
    expect(signals.filter(([, name]) => name === "SIGKILL")).toEqual([[100, "SIGKILL"]]);
  });

  it("skips a reused group with a live replacement leader", async () => {
    const replacement = { ...leader, startedAt: 20_500 };
    const { ops, signals } = fakeTree([[replacement, child]]);
    await killTreeAndOrphans(100, { ...owned, endedAt: 20_000 }, { graceMs: 0, ops });
    expect(signals).toEqual([]);
  });

  it("does not treat a shared session's leaderless group as belonging to the spawned process", async () => {
    const identity = { ...leader, sessionLeader: false, sessionId: "90" };
    const sibling = { ...child, pid: 101, ppid: 90, sessionId: "90" };
    const { ops, signals } = fakeTree([[sibling]]);
    await killTreeAndOrphans(
      100,
      { ...owned, posixIdentity: identity, endedAt: 20_000 },
      { graceMs: 0, ops },
    );
    expect(signals).toEqual([]);
  });

  it("cleans only individually verified members and their descendants after the leader exits", async () => {
    const orphan = { ...child, ppid: 1 };
    const descendant = { ...child, pid: 301, ppid: 300, startedAt: 22_000 };
    const foreignSession = { ...orphan, pid: 400, sessionId: "other", startedAt: 13_000 };
    const afterExit = { ...orphan, pid: 500, startedAt: 25_000 };
    const { ops, signals } = fakeTree([[orphan, descendant, foreignSession, afterExit]]);
    await killTreeAndOrphans(100, { ...owned, endedAt: 20_000 }, { graceMs: 0, ops });
    expect(new Set(signals.map(([pid]) => pid))).toEqual(new Set([300, 301]));
    expect(signals).toContainEqual([300, "SIGKILL"]);
    expect(signals).toContainEqual([301, "SIGKILL"]);
  });
});
