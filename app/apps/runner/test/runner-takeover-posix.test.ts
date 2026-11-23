import { createHash } from "node:crypto";
import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { readLock, stopRunner } from "../src";
import { assertSingleInstance, readTreeCleanup } from "../src/lock";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("starting beside a runner that does not answer (#588)", () => {
  it.each([
    "late child alone",
    "late Linux child after root recheck",
    "group change",
    "session change",
    "unknown ownership",
  ])("handles %s after the first post-TERM inventory fails", async (scenario) => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const linux = scenario === "late Linux child after root recheck";
    const lock = lockOf({ pid: 500_000 });
    const root = {
      pid: lock.pid,
      ppid: 1,
      pgid: lock.pid,
      sessionId: String(lock.pid),
      sessionLeader: true,
      startedAt: Date.parse(lock.startedAt) - 1_000,
      processInstance: "boot:root",
    };
    const known = {
      pid: root.pid + 1,
      ppid: root.pid,
      pgid: root.pid,
      sessionId: root.sessionId,
      startedAt: root.startedAt + 5,
      processInstance: "boot:known",
      parentInstance: root.processInstance,
    };
    const changesGroup = scenario === "group change" || scenario === "session change";
    const moved = {
      ...known,
      ppid: 1,
      pgid: known.pid,
      sessionId: scenario === "session change" ? String(known.pid) : root.sessionId,
      sessionLeader: scenario === "session change",
    };
    let now = Date.parse(lock.startedAt) + 1;
    const late = {
      ...moved,
      pid: root.pid + 2,
      pgid: root.pid + 2,
      sessionId: root.sessionId,
      sessionLeader: false,
      startedAt: now + 10,
      processInstance: "boot:late",
      parentInstance: linux
        ? undefined
        : scenario === "unknown ownership"
          ? "boot:reused-root"
          : root.processInstance,
    };
    const unrelated = {
      ...late,
      pid: root.pid + 3,
      pgid: root.pid + 3,
      sessionId: String(root.pid + 3),
      sessionLeader: true,
      processInstance: "boot:unrelated",
      parentInstance: "boot:other",
    };
    fixture.writeLockFile(lock);
    let rows: tree.PosixProcessEntry[] = changesGroup
      ? [root, known, unrelated]
      : [root, unrelated];
    let failed = false;
    const signals: Array<[number, NodeJS.Signals]> = [];
    const ops: tree.KillTreeOps = {
      platform: linux ? "linux" : "darwin",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: (pgid) => rows.some((row) => row.pgid === pgid),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => {
        if (signals.length && !failed) {
          failed = true;
          throw new Error("process table unavailable");
        }
        return rows;
      },
      signalTable: async (pids) => rows.filter((row) => pids.includes(row.pid)),
      signal: (pid, signal) => {
        signals.push([pid, signal]);
        if (pid === -root.pid && signal === "SIGTERM") {
          now += 20;
          rows = linux
            ? [root, late, unrelated]
            : changesGroup
              ? [moved, late, unrelated]
              : [late, unrelated];
        } else if (signal === "SIGKILL") {
          rows = rows.filter((row) => row.pid !== pid);
        }
      },
    };
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify, options) =>
        killTree(pid, grace, verify, { ...options, ops }),
      );
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    const start = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(root.startedAt);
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
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      if (linux) {
        expect(readTreeCleanup(lockFile, lock)?.sessionObservedAt).toBe(now);
        rows = [late, unrelated];
      }
      expect(readLock(lockFile)).toEqual(lock);
      expect(readTreeCleanup(lockFile, lock)?.known.map((row) => row.pid)).toEqual(
        changesGroup ? [root.pid, known.pid] : [root.pid],
      );
      expect(signals).toEqual([[-root.pid, "SIGTERM"]]);

      if (scenario === "unknown ownership") {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
        expect(readLock(lockFile)).toEqual(lock);
        expect(signals).toEqual([[-root.pid, "SIGTERM"]]);
        expect(rows).toEqual([late, unrelated]);
      } else {
        const claim = await assertSingleInstance(lockFile, home);
        try {
          const expected = changesGroup ? [known.pid, late.pid] : [late.pid];
          expect(signals).toEqual([
            [-root.pid, "SIGTERM"],
            ...expected.map((pid) => [pid, "SIGKILL"]),
          ]);
          expect(rows).toEqual([unrelated]);
          expect(existsSync(`${lockFile}.cleanup`)).toBe(false);
        } finally {
          claim.release();
        }
      }
      expect(lookup).toHaveBeenCalledExactlyOnceWith(root.pid);
    } finally {
      lookup.mockRestore();
      fetch.mockRestore();
      start.mockRestore();
      alive.mockRestore();
      kill.mockRestore();
    }
  });

  it.each([
    ["stop", "darwin"],
    ["takeover", "darwin"],
    ["stop", "linux"],
    ["takeover", "linux"],
  ] as const)(
    "rejects a same-tick replacement before %s can signal it on %s",
    async (action, platform) => {
      const { home } = fixture;
      const lockFile = join(home, "runner", "runner.json");
      const written = Date.parse("2026-11-21T10:00:05.500Z");
      const old = lockOf({ pid: 42, startedAt: new Date(written).toISOString() });
      fixture.writeLockFile(old);
      writeFileSync(
        `${lockFile}.shutdown`,
        JSON.stringify({
          generation: createHash("sha256").update(old.token).digest("hex"),
          deadline: Date.now() - 1,
        }),
      );
      const owner = {
        pid: old.pid,
        ppid: 1,
        pgid: old.pid,
        sessionId: String(old.pid),
        sessionLeader: true,
        exe: process.execPath,
        argv: [process.execPath, "runner.js", "--home", home],
        commandLine: null,
        cwd: home,
        startedAt: platform === "linux" ? written - 10 : written - 0.25,
        processInstance: platform === "linux" ? "boot:device:old" : undefined,
      };
      const replacement =
        platform === "linux"
          ? { ...owner, processInstance: "boot:device:new" }
          : { ...owner, startedAt: written + 0.25 };
      const signal = vi.fn();
      const ops: tree.KillTreeOps = {
        platform,
        isAlive: () => true,
        isGroupAlive: () => true,
        now: () => 0,
        sleep: async () => {},
        windowsTable: async () => [],
        posixTable: async () => [replacement],
        signal,
      };
      const killTree = tree.killTree;
      const alive = vi.spyOn(tree, "isAlive").mockReturnValue(true);
      const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(written);
      const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([owner]);
      const kill = vi
        .spyOn(tree, "killTree")
        .mockImplementation((pid, grace, verify, options) =>
          killTree(pid, grace, verify, { ...options, ops }),
        );
      try {
        if (action === "stop") {
          await expect(stopRunner(lockFile)).resolves.toBeUndefined();
        } else {
          await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
            "process identity changed",
          );
        }
        expect(kill).toHaveBeenCalledOnce();
        expect(signal).not.toHaveBeenCalled();
        expect(readLock(lockFile)).toEqual(old);
      } finally {
        kill.mockRestore();
        tableSpy.mockRestore();
        startTime.mockRestore();
        alive.mockRestore();
      }
    },
  );

  it.each(["takeover", "stop"])("retries pending tree cleanup started by %s", async (initiator) => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const root = {
      pid: 500_000,
      ppid: 1,
      pgid: 500_000,
      sessionId: "500000",
      sessionLeader: true,
      startedAt: Date.now() - 1_000,
    };
    const late = {
      pid: root.pid + 1,
      ppid: 1,
      pgid: root.pid,
      sessionId: root.sessionId,
      startedAt: Date.now(),
    };
    const unrelated = { ...late, pid: late.pid + 1, sessionId: "other", pgid: late.pid + 1 };
    const reused = { ...root, startedAt: late.startedAt + 1 };
    const lock = lockOf({ pid: root.pid });
    fixture.writeLockFile(lock);
    let rows: tree.PosixProcessEntry[] = [root, unrelated];
    let now = Date.now();
    let canExit = false;
    const signals: Array<[number, NodeJS.Signals]> = [];
    const ops: tree.KillTreeOps = {
      platform: "darwin",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: (pgid) => rows.some((row) => row.pgid === pgid),
      now: () => now,
      sleep: async (ms) => {
        now += ms;
      },
      windowsTable: async () => [],
      posixTable: async () => rows,
      signal: (pid, signal) => {
        signals.push([pid, signal]);
        if (pid === -root.pid && signal === "SIGTERM") rows = [late, unrelated];
        if (pid === late.pid && signal === "SIGKILL" && canExit) rows = [unrelated];
      },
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
      if (initiator === "stop") {
        writeFileSync(
          `${lockFile}.shutdown`,
          JSON.stringify({
            generation: createHash("sha256").update(lock.token).digest("hex"),
            deadline: Date.now() - 1,
          }),
        );
        await expect(stopRunner(lockFile)).resolves.toBeUndefined();
      } else {
        await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
          "Failed to stop previous runner",
        );
      }
      expect(readLock(lockFile)).toEqual(lock);
      expect(existsSync(`${lockFile}.cleanup`)).toBe(true);
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
      expect(signals).toEqual([
        [-root.pid, "SIGTERM"],
        [late.pid, "SIGKILL"],
      ]);

      rows = [reused, late, unrelated];
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "process identity changed",
      );
      expect(signals).toHaveLength(2);
      expect(readLock(lockFile)).toEqual(lock);

      rows = [late, unrelated];
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to stop previous runner",
      );
      expect(signals).toHaveLength(3);
      canExit = true;
      const ownership = await assertSingleInstance(lockFile, home);
      try {
        expect(existsSync(`${lockFile}.cleanup`)).toBe(false);
        expect(rows).toEqual([unrelated]);
        expect(signals).toEqual([
          [-root.pid, "SIGTERM"],
          [late.pid, "SIGKILL"],
          [late.pid, "SIGKILL"],
          [late.pid, "SIGKILL"],
        ]);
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
