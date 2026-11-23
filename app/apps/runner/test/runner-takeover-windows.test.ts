import { existsSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { readLock, stopRunner } from "../src";
import { assertSingleInstance, readTreeCleanup } from "../src/lock";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { setPlatform } from "./helpers";
import { lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("starting beside a runner that does not answer (#588)", () => {
  it.each([
    ["takeover", "vacant"],
    ["takeover", "reused"],
    ["takeover", "reused with late child"],
    ["takeover", "unobserved intermediary"],
    ["takeover", "vanished root reuse"],
    ["stop", "reused"],
  ] as const)("recovers a timed-out root handle on %s with a %s PID", async (action, rootPid) => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const epoch = 1_700_000_000_000;
    const lock = lockOf({ pid: 500_000, startedAt: new Date(epoch + 1_000).toISOString() });
    const row = (pid: number, ppid: number, delta: number): tree.ProcessEntry => ({
      pid,
      ppid,
      startedAt: epoch + delta,
      windowsCreationTime: String(133444736000000000n + BigInt(delta) * 10_000n),
    });
    const root = row(lock.pid, 1, 0);
    const known = row(root.pid + 1, root.pid, 500);
    const oldChild = row(root.pid + 2, root.pid, 600);
    const reusedChild = row(oldChild.pid, root.pid, 6_100);
    const unseen = row(root.pid + 3, root.pid, -100);
    const late = row(root.pid + 4, root.pid, 2_010);
    const afterQuery = row(root.pid + 5, root.pid, 2_050);
    const reusedRoot = row(root.pid, 1, 6_000);
    const intermediary = row(
      rootPid === "vanished root reuse" ? root.pid : root.pid + 6,
      known.pid,
      7_005,
    );
    const orphan = row(root.pid + 7, intermediary.pid, 7_010);
    const survivors =
      rootPid === "vanished root reuse"
        ? [unseen]
        : [reusedChild, unseen, ...(rootPid === "vacant" ? [] : [reusedRoot])];
    let now = epoch + 2_000;
    let rows = [root, known, oldChild];
    let omitOrphan = false;
    const terminateWindowsProcess = vi.fn(async (target: tree.ProcessEntry, deadline: number) => {
      const current = rows.find((entry) => entry.pid === target.pid);
      expect(current?.windowsCreationTime).toBe(target.windowsCreationTime);
      if (target.pid === root.pid) {
        now = deadline;
        rows = [
          known,
          late,
          ...survivors,
          ...(rootPid === "reused with late child" ? [afterQuery] : []),
        ];
        throw new Error("Windows process operation timed out");
      }
      rows = rows.filter((entry) => entry.pid !== target.pid);
      if (
        (rootPid === "unobserved intermediary" || rootPid === "vanished root reuse") &&
        target.pid === known.pid
      ) {
        now += 20;
        rows.push(orphan);
      }
      return now;
    });
    const ops: tree.KillTreeOps = {
      platform: "win32",
      isAlive: (pid) => rows.some((entry) => entry.pid === pid),
      isGroupAlive: () => false,
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => {
        if (now === epoch + 2_000) now += 20;
        return omitOrphan ? rows.filter((entry) => entry.pid !== orphan.pid) : rows;
      },
      posixTable: async () => [],
      signalTable: async () => {
        rows = [...rows, late];
        return rows;
      },
      signal: vi.fn(),
      terminateWindowsProcess,
      windowsProcessExitTime: async () => epoch + 6_000,
    };
    const killTree = tree.killTree;
    fixture.writeLockFile(lock);
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
    const health = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
    const wait = vi.spyOn(tree, "waitForExit").mockResolvedValue(rootPid === "vacant");
    const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        ...root,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: null,
        commandLine: null,
        cwd: null,
      },
    ]);
    const restorePlatform = setPlatform("win32");
    try {
      if (action === "stop") await expect(stopRunner(lockFile)).resolves.toBeUndefined();
      else
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
      expect(readLock(lockFile)).toEqual(lock);
      expect(readTreeCleanup(lockFile, lock)?.rootEndedAt).toBeUndefined();
      expect(readTreeCleanup(lockFile, lock)?.windowsRootTerminationRequested).toBe(true);
      expect(readTreeCleanup(lockFile, lock)?.known.map((entry) => entry.pid)).toEqual([
        root.pid,
        known.pid,
        oldChild.pid,
        late.pid,
      ]);
      expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(root, epoch + 7_000);

      if (action === "stop") await expect(stopRunner(lockFile)).resolves.toBe(root.pid);
      else if (rootPid === "reused with late child") {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(rows).toEqual([...survivors, afterQuery]);
        expect(readLock(lockFile)).toEqual(lock);
        expect(readTreeCleanup(lockFile, lock)?.windowsUnverified).toEqual([afterQuery.pid]);
        rows = survivors;
        (await assertSingleInstance(lockFile, home)).release();
      } else if (rootPid === "unobserved intermediary" || rootPid === "vanished root reuse") {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(rows).toEqual([...survivors, orphan]);
        expect(readLock(lockFile)).toEqual(lock);
        if (rootPid === "vanished root reuse") {
          expect(readTreeCleanup(lockFile, lock)?.rootEndedAt).toBe(epoch + 6_000);
        }
        expect(readTreeCleanup(lockFile, lock)?.windowsCensusUnverified).toContain(orphan.pid);
        omitOrphan = true;
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(readLock(lockFile)).toEqual(lock);
        expect(readTreeCleanup(lockFile, lock)?.windowsCensusUnverified).toContain(orphan.pid);
        expect(ops.signal).not.toHaveBeenCalled();
        rows = survivors;
        (await assertSingleInstance(lockFile, home)).release();
      } else if (rootPid === "vacant") {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(readLock(lockFile)).toEqual(lock);
        expect(readTreeCleanup(lockFile, lock)?.windowsCensusUnverified).toEqual([reusedChild.pid]);
        survivors.shift();
        rows = survivors;
        (await assertSingleInstance(lockFile, home)).release();
      } else (await assertSingleInstance(lockFile, home)).release();
      expect(terminateWindowsProcess.mock.calls).toEqual([
        [root, epoch + 7_000],
        [expect.objectContaining(known), epoch + 12_000],
        [expect.objectContaining(late), epoch + 12_000],
      ]);
      expect(rows).toEqual(survivors);
      expect(readTreeCleanup(lockFile, lock)).toBeUndefined();
      expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
      expect(wait).not.toHaveBeenCalled();
    } finally {
      restorePlatform();
      wait.mockRestore();
      lookup.mockRestore();
      health.mockRestore();
      start.mockRestore();
      alive.mockRestore();
      kill.mockRestore();
    }
  });

  it.each(["vacant", "reused", "live descendant", "unknown descendant"])(
    "takes over after the first CIM failure and self-exit only when safe (%s)",
    async (scenario) => {
      const { home } = fixture;
      const lockFile = join(home, "runner", "runner.json");
      const epoch = 1_700_000_000_000;
      const lock = lockOf({ pid: 500_000, startedAt: new Date(epoch + 1_000).toISOString() });
      const root = {
        pid: lock.pid,
        ppid: 1,
        startedAt: epoch,
        windowsCreationTime: "133444736000000000",
      };
      fixture.writeLockFile(lock);
      const replacement = {
        ...root,
        startedAt: epoch + 2_000,
        windowsCreationTime: "133444736020000000",
      };
      const descendant = {
        pid: root.pid + 1,
        ppid: root.pid,
        startedAt: scenario === "unknown descendant" ? null : epoch + 1_500,
      };
      const grandchild = { pid: root.pid + 2, ppid: descendant.pid, startedAt: epoch + 1_600 };
      const unrelated = { pid: root.pid + 3, ppid: root.pid, startedAt: epoch - 100 };
      const replacementChild = { ...grandchild, ppid: root.pid, startedAt: epoch + 2_100 };
      const hasDescendant = scenario === "live descendant" || scenario === "unknown descendant";
      let rows: tree.ProcessEntry[] = [root];
      let now = epoch + 1_200;
      const windowsTable = vi
        .fn(async (_deadline: number) => rows)
        .mockImplementationOnce(async () => {
          rows = [];
          now = epoch + 2_500;
          throw new Error("CIM unavailable");
        });
      const ops: tree.KillTreeOps = {
        platform: "win32",
        isAlive: (pid) => rows.some((row) => row.pid === pid),
        isGroupAlive: () => false,
        now: () => now,
        sleep: async (ms) => {
          now += ms;
        },
        windowsTable,
        posixTable: async () => [],
        signal: vi.fn(),
        terminateWindowsProcess: vi.fn(),
      };
      const killTree = tree.killTree;
      const kill = vi
        .spyOn(tree, "killTree")
        .mockImplementation((pid, grace, verify, options) =>
          killTree(pid, grace, verify, { ...options, ops }),
        );
      const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
      const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
      const wait = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
      const fetch = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
      const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
        {
          ...root,
          argv: [process.execPath, "runner.js", "--home", home],
          exe: null,
          commandLine: null,
          cwd: null,
        },
      ]);
      const restorePlatform = setPlatform("win32");
      try {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(readTreeCleanup(lockFile, lock)?.root).toEqual(root);
        expect(readTreeCleanup(lockFile, lock)?.windowsRootTerminationRequested).toBeUndefined();
        const replacements = [replacement, replacementChild, unrelated];
        if (scenario === "reused") {
          rows = replacements;
          windowsTable.mockImplementationOnce(async () => {
            rows = [...replacements, descendant];
            return replacements;
          });
          await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
            "Failed to stop previous runner",
          );
          expect(readLock(lockFile)).toEqual(lock);
          expect(windowsTable.mock.calls.slice(-2)).toEqual([[now + 5_000], [now + 5_000]]);
        }
        if (hasDescendant) {
          rows = [descendant, grandchild];
          await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
            "Failed to stop previous runner",
          );
          expect(readLock(lockFile)).toEqual(lock);

          rows = [grandchild];
          await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
            "Failed to stop previous runner",
          );
          expect(readLock(lockFile)).toEqual(lock);
        }
        rows = scenario === "reused" ? replacements : [];
        const retryDeadline = now + 5_000;
        (await assertSingleInstance(lockFile, home)).release();
        expect(windowsTable).toHaveBeenLastCalledWith(retryDeadline);
        expect(readTreeCleanup(lockFile, lock)).toBeUndefined();
        expect(ops.terminateWindowsProcess).not.toHaveBeenCalled();
        expect(ops.signal).not.toHaveBeenCalled();
        expect(wait).not.toHaveBeenCalled();
        expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
      } finally {
        restorePlatform();
        wait.mockRestore();
        lookup.mockRestore();
        fetch.mockRestore();
        start.mockRestore();
        alive.mockRestore();
        kill.mockRestore();
      }
    },
  );

  it("retains Windows descendant identities when CIM fails after the runner dies", async () => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const now = Date.now();
    const root = { pid: 500_000, ppid: 1, startedAt: now - 1_000 };
    const parent = { pid: 500_001, ppid: root.pid, startedAt: now - 900 };
    const child = { pid: 500_002, ppid: parent.pid, startedAt: now - 800 };
    const reused = { ...parent, ppid: 1, startedAt: now + 1 };
    const lock = lockOf({ pid: root.pid });
    fixture.writeLockFile(lock);
    let rows: tree.ProcessEntry[] = [root, parent, child];
    let clock = now;
    const windowsTable = vi.fn(async () => rows);
    windowsTable
      .mockImplementationOnce(async () => rows)
      .mockRejectedValueOnce(new Error("CIM failed"));
    const terminateWindowsProcess = vi.fn(async (target: tree.ProcessEntry) => {
      rows =
        target.pid === root.pid ? [reused, child] : rows.filter((row) => row.pid !== target.pid);
      return clock;
    });
    const ops: tree.KillTreeOps = {
      platform: "win32",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: () => false,
      now: () => clock,
      sleep: async (ms) => {
        clock += ms;
      },
      windowsTable,
      posixTable: async () => [],
      signalTable: async (pids) => rows.filter((row) => pids.includes(row.pid)),
      terminateWindowsProcess,
      signal: vi.fn(),
    };
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
    const health = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Runner is silent"));
    const lookup = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        ...root,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: null,
        commandLine: null,
        cwd: null,
      },
    ]);
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(readLock(lockFile)).toEqual(lock);
      expect(existsSync(`${lockFile}.cleanup`)).toBe(true);
      expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(root, now + 5_000);

      rows = [reused, { ...child, startedAt: null }];
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(existsSync(`${lockFile}.cleanup`)).toBe(true);
      expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(root, now + 5_000);

      rows = [reused, child];
      const ownership = await assertSingleInstance(lockFile, home);
      try {
        expect(terminateWindowsProcess.mock.calls.map(([target]) => target.pid)).toEqual([
          root.pid,
          child.pid,
        ]);
        expect(rows).toEqual([reused]);
        expect(existsSync(`${lockFile}.cleanup`)).toBe(false);
        expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
      } finally {
        ownership.release();
      }
    } finally {
      kill.mockRestore();
      lookup.mockRestore();
      health.mockRestore();
      start.mockRestore();
      alive.mockRestore();
    }
  });
});
