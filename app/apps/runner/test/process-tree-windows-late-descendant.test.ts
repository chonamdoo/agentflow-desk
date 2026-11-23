import { expect, it, vi } from "vitest";
import {
  type KillTreeOps,
  killTree,
  type ProcessEntry,
  type TreeCleanup,
} from "../src/process/tree";
import { makeWindowsTreeOps, row } from "./process-tree-fixtures";

it.each(["verified exit", "reused during inventory", "unknown exit", "CIM failure"] as const)(
  "rescans after a known ancestor disappears during Windows takeover (%s)",
  async (scenario) => {
    const epoch = 1_700_000_000_000;
    const exactRow = (pid: number, ppid: number, offset: number): ProcessEntry => ({
      ...row(pid, ppid, epoch + offset),
      windowsCreationTime: String(133444736000000000n + BigInt(offset) * 10_000n),
    });
    const root = exactRow(100, 1, 0);
    const child = exactRow(300, root.pid, 1_000);
    const grandchild = exactRow(301, child.pid, 2_050);
    const replacement = exactRow(child.pid, 1, 2_100);
    const unrelated = exactRow(400, replacement.pid, 2_150);
    let elapsed = 2_000;
    let inventory = [child];
    let saved: TreeCleanup = {
      platform: "win32",
      root,
      known: [root, child],
      rootObservedAt: epoch + 1_900,
      windowsRootTerminationRequested: true,
    };
    const windowsTable = vi.fn(async () => inventory);
    windowsTable.mockImplementationOnce(async () => {
      elapsed = 2_075;
      if (scenario === "reused during inventory") {
        elapsed = 2_150;
        inventory = [grandchild, replacement, unrelated];
        return [replacement, unrelated];
      }
      inventory = [grandchild];
      return [child];
    });
    windowsTable.mockImplementationOnce(async () => {
      if (scenario === "CIM failure") throw new Error("incomplete CIM inventory");
      if (scenario === "verified exit") return inventory;
      inventory = [grandchild, replacement, unrelated];
      return inventory;
    });
    const terminateWindowsProcess = vi.fn(async (target: ProcessEntry) => {
      inventory = inventory.filter(
        (entry) =>
          entry.pid !== target.pid || entry.windowsCreationTime !== target.windowsCreationTime,
      );
      if (scenario === "verified exit") inventory.push(replacement, unrelated);
      return epoch + elapsed;
    });
    const hasExitTime = scenario === "verified exit";
    const windowsProcessExitTime = vi.fn(async (target: ProcessEntry) => {
      const reused = inventory.some(
        (entry) =>
          entry.pid === target.pid && entry.windowsCreationTime !== target.windowsCreationTime,
      );
      return hasExitTime && target.pid === child.pid && !reused ? epoch + 2_075 : null;
    });
    const ops: KillTreeOps = {
      ...makeWindowsTreeOps({ before: [] }),
      now: () => epoch + elapsed,
      windowsNow: () => elapsed,
      sleep: async (ms) => {
        elapsed += ms;
      },
      isAlive: (pid) => inventory.some((entry) => entry.pid === pid),
      windowsTable,
      windowsProcessExitTime,
      terminateWindowsProcess,
    };

    const result = await killTree(root.pid, 0, undefined, {
      ops,
      waitForTreeMs: 1_000,
      cleanup: {
        previous: saved,
        save: (state: TreeCleanup) => {
          saved = state;
        },
      },
    });

    expect(windowsTable.mock.calls.length).toBeGreaterThanOrEqual(2);
    if (hasExitTime) {
      expect(result).toBeUndefined();
      expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining(grandchild),
        3_000,
      );
      expect(inventory).toEqual([replacement, unrelated]);
    } else {
      expect(result).toBe(false);
      expect(terminateWindowsProcess).not.toHaveBeenCalled();
      expect(inventory).toContain(grandchild);
      expect(saved.known).toContainEqual(expect.objectContaining({ pid: child.pid }));
      if (scenario === "unknown exit") expect(saved.windowsUnverified).toEqual([grandchild.pid]);
    }
    for (const args of windowsTable.mock.calls) expect(args).toEqual([3_000]);
  },
);
