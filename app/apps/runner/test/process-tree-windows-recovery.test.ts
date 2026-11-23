import { describe, expect, it, vi } from "vitest";
import {
  type KillTreeOps,
  killTree,
  type ProcessEntry,
  type TreeCleanup,
} from "../src/process/tree";
import { makeWindowsTreeOps, row } from "./process-tree-fixtures";

describe("killTree Windows recovery", () => {
  it("retains children found during the final CIM lookup and until verified root exit", async () => {
    const root = row(100, 1, 10_000);
    const older = row(300, root.pid, 12_000);
    const late = row(300, root.pid, 20_010);
    const last = row(301, root.pid, 20_030);
    const ambiguous = row(400, root.pid, 20_100);
    const killed: number[] = [];
    let rows = [root, older];
    let now = 20_000;
    let failInventory = true;
    let saved: TreeCleanup | undefined;
    const ops: KillTreeOps = {
      ...makeWindowsTreeOps({ before: [] }),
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
          rows = [late, last, ambiguous];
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
    now = ambiguous.startedAt ?? now;
    expect(await stop()).toBe(false);
    expect(killed).toEqual([root.pid, late.pid, last.pid]);
    expect(rows).toEqual([ambiguous]);
    expect(saved?.windowsCensusUnverified).toEqual([ambiguous.pid]);
    rows = [];
    expect(await stop()).toBeUndefined();
    expect(killed).toEqual([root.pid, late.pid, last.pid]);
  });

  it.each([false, true])(
    "persists a child seen only in the final CIM read before the root stop response is lost (mixed read: %s)",
    async (mixed) => {
      const epoch = 1_700_000_000_000;
      const exactRow = (pid: number, ppid: number, offset: number): ProcessEntry => ({
        ...row(pid, ppid, epoch + offset),
        windowsCreationTime: String(133444736000000000n + BigInt(offset) * 10_000n),
      });
      const root = exactRow(100, 1, 0);
      const child = exactRow(300, root.pid, 1_000);
      const late = exactRow(301, root.pid, 2_050);
      const replacement = exactRow(root.pid, 1, mixed ? 2_150 : 2_250);
      const unrelated = exactRow(400, replacement.pid, mixed ? 2_175 : 2_275);
      let elapsed = 2_000;
      let inventory = [root, child];
      let saved: TreeCleanup | undefined;
      let rootRequestState: TreeCleanup | undefined;
      const windowsTable = vi.fn(async () => {
        elapsed += 100;
        return inventory;
      });
      const signalTable = vi.fn(async () => {
        elapsed += 100;
        return [root, child, late, ...(mixed ? [unrelated] : [])];
      });
      const terminateWindowsProcess = vi.fn(async (target: ProcessEntry, deadline: number) => {
        if (target.pid === root.pid) {
          rootRequestState = saved;
          elapsed = deadline;
          inventory = [replacement, child, late, unrelated];
          throw new Error("Windows process operation timed out");
        }
        inventory = inventory.filter((entry) => entry.pid !== target.pid);
        return epoch + elapsed;
      });
      const ops: KillTreeOps = {
        ...makeWindowsTreeOps({ before: [] }),
        now: () => epoch + elapsed,
        windowsNow: () => elapsed,
        isAlive: (pid) => inventory.some((entry) => entry.pid === pid),
        sleep: async (ms) => {
          elapsed += ms;
        },
        windowsTable,
        signalTable,
        terminateWindowsProcess,
      };
      const stop = () =>
        killTree(
          root.pid,
          0,
          (alive, _, current) =>
            !alive || current?.windowsCreationTime === root.windowsCreationTime,
          {
            ops,
            waitForTreeMs: 5_000,
            verifiedRoot: root,
            cleanup: {
              previous: saved,
              save: (state: TreeCleanup) => {
                saved = state;
              },
            },
          },
        );

      expect(await stop()).toBe(false);
      expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(root, 7_000);
      expect(windowsTable).toHaveBeenCalledExactlyOnceWith(7_000);
      expect(signalTable).toHaveBeenCalledExactlyOnceWith([root.pid], 7_000);

      expect(await stop()).toBe(mixed ? false : undefined);
      expect(inventory).toEqual([replacement, unrelated]);
      expect(rootRequestState?.windowsRootTerminationRequested).toBe(true);
      expect(rootRequestState?.rootEndedAt).toBeUndefined();
      expect(rootRequestState?.known.map((entry) => entry.pid)).toEqual([
        root.pid,
        child.pid,
        late.pid,
      ]);
      expect(rootRequestState?.windowsUnverified).toEqual(mixed ? [unrelated.pid] : []);
      expect(
        terminateWindowsProcess.mock.calls.map(([target, deadline]) => [target.pid, deadline]),
      ).toEqual([
        [root.pid, 7_000],
        [child.pid, 12_000],
        [late.pid, 12_000],
      ]);
    },
  );

  it.each([false, true])(
    "keeps the final CIM child and checks a post-query birth after a lost reply (exit time available: %s)",
    async (hasExitTime) => {
      const epoch = 1_700_000_000_000;
      const exactRow = (pid: number, ppid: number, offset: number): ProcessEntry => ({
        ...row(pid, ppid, epoch + offset),
        windowsCreationTime: String(133444736000000000n + BigInt(offset) * 10_000n),
      });
      const root = exactRow(100, 1, 0);
      const duringQuery = exactRow(300, root.pid, 2_050);
      const afterQuery = exactRow(301, root.pid, 2_150);
      const grandchild = exactRow(302, duringQuery.pid, 2_160);
      const afterExit = exactRow(400, root.pid, 2_250);
      let elapsed = 2_000;
      let inventory = [root];
      let saved: TreeCleanup | undefined;
      const windowsProcessExitTime = vi.fn(async () => (hasExitTime ? epoch + 2_200 : null));
      const terminateWindowsProcess = vi.fn(async (target: ProcessEntry, deadline: number) => {
        if (target.pid === root.pid) {
          elapsed = deadline;
          inventory = [duringQuery, afterQuery, grandchild, ...(hasExitTime ? [afterExit] : [])];
          throw new Error("Windows process operation timed out");
        }
        inventory = inventory.filter((entry) => entry.pid !== target.pid);
        return epoch + elapsed;
      });
      const ops: KillTreeOps = {
        ...makeWindowsTreeOps({ before: [] }),
        now: () => epoch + elapsed,
        windowsNow: () => elapsed,
        isAlive: (pid) => inventory.some((entry) => entry.pid === pid),
        sleep: async (ms) => {
          elapsed += ms;
        },
        windowsTable: async () => inventory,
        signalTable: async () => {
          elapsed += 100;
          inventory = [root, duringQuery];
          return [{ ...root, observedAt: epoch + elapsed }, duringQuery];
        },
        windowsProcessExitTime,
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
      expect(saved?.rootObservedAt).toBe(epoch + 2_100);
      expect(saved?.known.map(({ pid }) => pid)).toEqual([root.pid, duringQuery.pid]);
      expect(saved?.rootEndedAt).toBeUndefined();
      expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(root, 7_000);

      expect(await stop()).toBe(false);
      expect(windowsProcessExitTime).toHaveBeenCalledExactlyOnceWith(root, 12_000);
      expect(saved?.rootEndedAt).toBe(hasExitTime ? epoch + 2_200 : undefined);
      expect(saved?.windowsUnverified).toEqual(hasExitTime ? [] : [afterQuery.pid]);
      expect(
        terminateWindowsProcess.mock.calls.map(([target, deadline]) => [target.pid, deadline]),
      ).toEqual(
        hasExitTime
          ? [
              [100, 7_000],
              [300, 12_000],
              [302, 12_000],
              [301, 12_000],
            ]
          : [
              [100, 7_000],
              [300, 12_000],
              [302, 12_000],
            ],
      );
      expect(inventory).toEqual(hasExitTime ? [afterExit] : [afterQuery]);
      if (hasExitTime) expect(saved?.windowsCensusUnverified).toEqual([afterExit.pid]);
      inventory = [];
      expect(await stop()).toBeUndefined();
      expect(terminateWindowsProcess).toHaveBeenCalledTimes(hasExitTime ? 4 : 3);
    },
  );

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
      ...makeWindowsTreeOps({ before: [] }),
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

  it("refuses completion while an unverified child is alive but missing from CIM", async () => {
    const root = row(100, 1, 10_000);
    const child = row(300, root.pid, null);
    const alive = new Set([root.pid, child.pid]);
    const killed: number[] = [];
    const ops = makeWindowsTreeOps({ before: [root, child], alive, killed });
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
    const ops = makeWindowsTreeOps({ before: [root, parent] });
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
