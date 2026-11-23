import type { KillTreeOps, ProcessEntry } from "../src/process/tree";

/**
 * Finding what a process started (#412). On Windows a process keeps the pid of a parent that
 * exited, and pids are reused: processes naming a pid as their parent may have been started by
 * an earlier process that had it, and must never be killed with it.
 */

export const row = (pid: number, ppid: number, startedAt: number | null): ProcessEntry => ({
  pid,
  ppid,
  startedAt,
});

/** A check's shell, pid 100, alive from 10 s to 20 s after the epoch; it has exited. */
export const life = { startedAt: 10_000, endedAt: 20_000 };
export const rows = [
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

export const makeWindowsTreeOps = (opts: {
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
