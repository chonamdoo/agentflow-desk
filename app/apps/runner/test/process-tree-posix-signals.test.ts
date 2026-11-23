import { describe, expect, it } from "vitest";
import {
  type KillTreeOps,
  killTree,
  type PosixProcessEntry,
  type TreeCleanup,
} from "../src/process/tree";

describe("killTree POSIX signal identity", () => {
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
});
