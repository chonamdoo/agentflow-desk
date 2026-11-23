import { describe, expect, it } from "vitest";
import {
  type KillTreeOps,
  killTree,
  killTreeAndOrphans,
  type PosixProcessEntry,
  type TreeOps,
} from "../src/process/tree";
import { life, rows } from "./process-tree-fixtures";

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
