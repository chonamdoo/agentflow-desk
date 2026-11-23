import { isAlive, killProcess, killTree, type VerifyProcess } from "./kill-tree";
import {
  type PosixProcessEntry,
  type ProcessEntry,
  type ProcessLife,
  posixProcessIdentities,
  processRows,
  samePosixIdentity,
  treeIn,
} from "./tree-inventory";

export {
  isAlive,
  type KillTreeOps,
  killProcess,
  killTree,
  type TreeCleanup,
  waitForExit,
} from "./kill-tree";
export {
  capturePosixProcess,
  captureProcessLife,
  getProcessStartTime,
  listDescendants,
  listPosixDescendants,
  type PosixProcessEntry,
  type ProcessEntry,
  type ProcessLife,
  parseProcessRows,
  parseProcessTable,
  samePosixIdentity,
  treeIn,
} from "./tree-inventory";

const isWindows = process.platform === "win32";

/**
 * Kill a process CodeDen spawned and everything it started, also when it has already exited.
 * - Windows: the children of an exited process keep its pid as their parent id, so they are
 *   still found, and pids are reused, so they are told apart from an earlier process's by start
 *   time (`treeIn` with `life`). The process, if it still runs, is ended first, then each one
 *   found on its own: never `taskkill /T`, which follows parent ids without that check.
 * - POSIX: such children are adopted by init, so the process must have been spawned as a
 *   session and group leader (`detached`) to find its orphaned group members. Check those
 *   members individually. A descendant that starts its own session can escape discovery.
 */
export async function killTreeAndOrphans(
  pid: number,
  life: ProcessLife,
  opts: { graceMs?: number; ops?: TreeOps } = {},
): Promise<void> {
  const ops = opts.ops ?? systemTreeOps;
  const graceMs = opts.graceMs ?? 2_000;
  if (ops.platform === "win32") {
    // Not seen exiting, so the pid is still its own: end it before it starts anything else.
    // From then on, nothing it started can have started later.
    if (life.endedAt === undefined && ops.isAlive(pid)) ops.killProcess(pid);
    const ended = { ...life, endedAt: life.endedAt ?? ops.now() };
    const rows = await ops.table().catch(() => [] as ProcessEntry[]);
    for (const child of treeIn(rows, pid, { checkStarts: true, root: ended })) {
      ops.killProcess(child);
    }
    return;
  }
  const identity = life.posixIdentity;
  if (!identity || identity.pid !== pid || identity.startedAt === null) return;
  const matchesRoot = (row?: PosixProcessEntry) =>
    row?.ppid === identity.ppid &&
    row.startedAt === identity.startedAt &&
    (samePosixIdentity(identity, row) || (identity.pgid !== pid && row.pgid === pid));
  const verifyRoot: VerifyProcess = (alive, _start, row) =>
    !alive || (life.endedAt === undefined && matchesRoot(row));
  const beforeRows = await ops.table().catch(() => null);
  if (!beforeRows) {
    if (life.endedAt === undefined && ops.isAlive(pid)) {
      await ops.killTree(pid, graceMs, verifyRoot);
    }
    return;
  }
  const before = new Map(beforeRows.map((row) => [row.pid, row]));
  const rootRow = before.get(pid);
  const rootIsOurs = life.endedAt === undefined && matchesRoot(rootRow);
  const descendants = rootIsOurs ? treeIn(beforeRows, pid, { checkStarts: true, slackMs: 0 }) : [];
  const memberTargets = new Set<number>(descendants);
  if (
    identity.pgid === pid &&
    identity.sessionLeader &&
    identity.sessionId != null &&
    (rootIsOurs || (!rootRow && life.endedAt !== undefined))
  ) {
    const until = life.endedAt ?? Infinity;
    for (const row of beforeRows) {
      if (
        row.pid !== pid &&
        row.pgid === pid &&
        row.sessionId === identity.sessionId &&
        row.startedAt !== null &&
        row.startedAt >= identity.startedAt &&
        row.startedAt <= until
      ) {
        memberTargets.add(row.pid);
        for (const child of treeIn(beforeRows, row.pid, { checkStarts: true, slackMs: 0 })) {
          memberTargets.add(child);
        }
      }
    }
  }
  memberTargets.delete(pid);
  if (rootIsOurs) {
    await ops.killTree(pid, graceMs, verifyRoot);
  }
  await Promise.all(
    [...memberTargets].map((memberPid) => {
      const member = before.get(memberPid);
      return ops.killTree(
        memberPid,
        graceMs,
        (alive, _start, row) => !alive || samePosixIdentity(member, row),
      );
    }),
  );
}

/** What `killTreeAndOrphans` does to processes; tests pass fakes. */
export interface TreeOps {
  platform: NodeJS.Platform;
  /** The system's process table. */
  table: () => Promise<PosixProcessEntry[]>;
  isAlive: (pid: number) => boolean;
  now: () => number;
  /** POSIX: `killTree`. */
  killTree: (pid: number, graceMs: number, verify?: VerifyProcess) => Promise<void>;
  /** End this one process (Windows). */
  killProcess: (pid: number) => void;
}

const systemTreeOps: TreeOps = {
  platform: process.platform,
  table: () => (isWindows ? processRows() : posixProcessIdentities()),
  isAlive,
  now: () => Date.now(),
  killTree: (pid, graceMs, verify) => killTree(pid, graceMs, verify),
  killProcess,
};
