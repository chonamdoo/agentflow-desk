import { describe, expect, it } from "vitest";
import {
  type KillTreeOps,
  killTree,
  type PosixProcessEntry,
  type TreeCleanup,
} from "../src/process/tree";

describe("killTree POSIX descendant recovery", () => {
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
