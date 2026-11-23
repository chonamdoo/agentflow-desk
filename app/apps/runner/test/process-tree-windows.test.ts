import { describe, expect, it, vi } from "vitest";
import { type KillTreeOps, killTree, type ProcessEntry } from "../src/process/tree";
import { makeWindowsTreeOps, row } from "./process-tree-fixtures";

describe("killTree on Windows", () => {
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
      ops: makeWindowsTreeOps({ before, now: 20_000, killed }),
    });
    expect(killed).toEqual([100, 300, 301]);
  });

  it("does nothing when verify rejects the root identity before killing", async () => {
    const before: ProcessEntry[] = [row(100, 1, 10_000), row(300, 100, 12_000)];
    const killed: number[] = [];
    await killTree(100, 2_000, () => false, {
      ops: makeWindowsTreeOps({ before, killed }),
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
      { ops: makeWindowsTreeOps({ before, killed }) },
    );
    expect(killed).toEqual([100]);
  });

  it("does not signal a reused child PID when the post-kill table cannot be read", async () => {
    let childStart = 12_000;
    const before = [row(100, 1, 10_000), row(300, 100, childStart)];
    const alive = new Set([100, 300]);
    const killed: number[] = [];
    const ops = makeWindowsTreeOps({ before, alive, killed });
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
      ...makeWindowsTreeOps({ before: [] }),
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
      ...makeWindowsTreeOps({ before: [] }),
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
});
