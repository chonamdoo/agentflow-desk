import { execFile } from "node:child_process";
import { readFile } from "node:fs/promises";
import { linuxProcessIdentities } from "./table";

const isWindows = process.platform === "win32";

function exec(file: string, args: string[], timeoutMs = 15_000): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(
      file,
      args,
      {
        windowsHide: true,
        timeout: timeoutMs,
        maxBuffer: 16 * 1024 * 1024,
        env: { ...process.env, LC_ALL: "C" },
      },
      (error, stdout) => (error ? reject(error) : resolve(stdout)),
    );
  });
}

/** True when a process with this pid exists (EPERM still means it exists). */
export function isAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

export async function getProcessStartTime(pid: number): Promise<number | null> {
  if (process.platform === "linux") {
    try {
      const stat = await readFile(`/proc/${pid}/stat`, "utf8");
      const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      const ticks = Number(fields[19]);
      if (!Number.isFinite(ticks)) return null;
      const procStat = await readFile("/proc/stat", "utf8");
      const bootSeconds = Number(/^btime (\d+)$/m.exec(procStat)?.[1] ?? Number.NaN);
      return Number.isFinite(bootSeconds + ticks) ? (bootSeconds + ticks / 100) * 1000 : null;
    } catch {
      return null;
    }
  }
  if (process.platform === "win32") {
    try {
      const out = await exec("powershell.exe", [
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        `Get-CimInstance Win32_Process -Filter "ProcessId = ${pid}" | ForEach-Object { if ($_.CreationDate) { ([DateTimeOffset]$_.CreationDate).ToUnixTimeMilliseconds() } }`,
      ]);
      const ms = out.trim() ? Number(out.trim()) : Number.NaN;
      return Number.isFinite(ms) ? ms : null;
    } catch {
      return null;
    }
  }
  try {
    const out = await exec("ps", ["-p", String(pid), "-o", "lstart="]);
    const ms = Date.parse(out.trim());
    return Number.isFinite(ms) ? ms : null;
  } catch {
    return null;
  }
}

export async function waitForExit(pid: number, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (!isAlive(pid)) return true;
    await new Promise((r) => setTimeout(r, 100));
  }
  return !isAlive(pid);
}

function isGroupAlive(pgid: number): boolean {
  if (isWindows || pgid <= 1) return false;
  try {
    process.kill(-pgid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

export interface PosixProcessEntry extends ProcessEntry {
  pgid?: number | null;
  sessionId?: string | null;
}

export interface KillTreeOps {
  platform: NodeJS.Platform;
  isAlive: (pid: number) => boolean;
  isGroupAlive: (pgid: number) => boolean;
  now: () => number;
  sleep: (ms: number) => Promise<void>;
  windowsTable: () => Promise<ProcessEntry[]>;
  posixTable: () => Promise<PosixProcessEntry[]>;
  killProcess: (pid: number) => void;
  signal: (target: number, signal: NodeJS.Signals) => void;
}

const defaultKillTreeOps: KillTreeOps = {
  platform: process.platform,
  isAlive,
  isGroupAlive,
  now: () => Date.now(),
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  windowsTable: () => processRows(),
  posixTable: () => posixProcessIdentities(),
  killProcess,
  signal: (target, sig) => {
    try {
      process.kill(target, sig);
    } catch {
      // gone, or not a group leader
    }
  },
};

/**
 * Kill a process and everything it started.
 * - Windows: end the root, then end each verified descendant individually.
 * - POSIX: signal the process group (children are spawned as group leaders), then the pid.
 *   `SIGTERM` first; `SIGKILL` after `graceMs` if anything is still alive.
 */
export async function killTree(
  pid: number,
  graceMs = 2_000,
  verify?: (rootAlive: boolean, startedAt: number | null) => boolean,
  opts?: { ops?: KillTreeOps },
): Promise<void> {
  const ops = opts?.ops ?? defaultKillTreeOps;
  if (!ops.isAlive(pid)) return;
  if (ops.platform === "win32") {
    const beforeRows = await ops.windowsTable().catch(() => [] as ProcessEntry[]);
    const rootStart = beforeRows.find((row) => row.pid === pid)?.startedAt ?? null;
    if (!ops.isAlive(pid)) return;
    if (verify && !verify(true, rootStart)) return;
    if (rootStart === null) {
      ops.killProcess(pid);
      return;
    }
    ops.killProcess(pid);
    const endedAt = ops.now();
    const afterRows = await ops.windowsTable().catch(() => null);
    if (!afterRows) return;
    const beforeStarts = new Map(beforeRows.map((row) => [row.pid, row.startedAt]));
    const afterStarts = new Map(afterRows.map((row) => [row.pid, row.startedAt]));
    const afterRootAlive = ops.isAlive(pid);
    if (verify && !verify(afterRootAlive, afterStarts.get(pid) ?? null)) return;
    const reusedRoot = afterRows.find(
      (row) => row.pid === pid && row.startedAt !== null && row.startedAt !== rootStart,
    );
    const until =
      reusedRoot?.startedAt !== undefined && reusedRoot.startedAt !== null
        ? Math.min(endedAt, reusedRoot.startedAt - 1)
        : endedAt;
    const life = { startedAt: rootStart, endedAt: until };
    const beforeDescendants = treeIn(beforeRows, pid, {
      checkStarts: true,
      root: life,
      slackMs: 0,
    });
    const afterDescendants = treeIn(afterRows, pid, { checkStarts: true, root: life, slackMs: 0 });
    const targets = new Set<number>([
      ...afterDescendants.filter(
        (child) => !beforeStarts.has(child) || sameStart(child, beforeStarts, afterStarts),
      ),
      ...beforeDescendants.filter((child) => sameStart(child, beforeStarts, afterStarts)),
    ]);
    targets.delete(pid);
    for (const child of targets) {
      ops.killProcess(child);
    }
    return;
  }

  const rows = await ops.posixTable().catch(() => [] as PosixProcessEntry[]);
  const starts = new Map(rows.map((row) => [row.pid, row.startedAt]));
  const rootRow = rows.find((row) => row.pid === pid);
  const rootStart = rootRow?.startedAt ?? null;
  const rootIsGroupLeader = rootStart !== null && rootRow?.pgid === pid;
  const rootSession = rootRow?.sessionId;
  const descendants = treeIn(rows, pid, { checkStarts: false });
  if (!ops.isAlive(pid) || (verify && !verify(true, rootStart))) return;
  for (const target of [...(rootIsGroupLeader ? [-pid] : []), pid, ...descendants]) {
    ops.signal(target, "SIGTERM");
  }

  const deadline = ops.now() + graceMs;
  while (ops.now() < deadline) {
    if (
      ![pid, ...descendants].some((p) => ops.isAlive(p)) &&
      (!rootIsGroupLeader || !ops.isGroupAlive(pid))
    ) {
      return;
    }
    await ops.sleep(50);
  }

  const currentRows = await ops.posixTable().catch(() => [] as PosixProcessEntry[]);
  const currentStarts = new Map(currentRows.map((row) => [row.pid, row.startedAt]));
  const rootAlive = ops.isAlive(pid);
  if (verify && !verify(rootAlive, currentStarts.get(pid) ?? null)) return;
  if (rootAlive && !sameStart(pid, starts, currentStarts)) return;
  const verifiedChildren = new Set<number>(
    descendants.filter((child) => sameStart(child, starts, currentStarts)),
  );
  if (rootAlive) {
    for (const child of treeIn(currentRows, pid, { checkStarts: false })) {
      verifiedChildren.add(child);
    }
  }
  const currentRoot = currentRows.find((row) => row.pid === pid);
  const originalGroupMembers = new Set(
    rows
      .filter(
        (row) =>
          row.pgid === pid &&
          row.sessionId === rootSession &&
          row.startedAt !== null &&
          rootStart !== null &&
          row.startedAt >= rootStart,
      )
      .map((row) => row.pid),
  );
  const currentGroup = currentRows.filter((row) => row.pgid === pid);
  const sameGroup =
    rootIsGroupLeader &&
    (currentRoot
      ? currentRoot.pgid === pid &&
        currentRoot.startedAt === rootStart &&
        currentRoot.sessionId === rootSession
      : rootSession != null &&
        currentGroup.every((row) => row.sessionId === rootSession) &&
        currentGroup.some(
          (row) => originalGroupMembers.has(row.pid) && sameStart(row.pid, starts, currentStarts),
        ));
  if (rootIsGroupLeader) {
    for (const row of currentRows) {
      if (
        row.pid !== pid &&
        originalGroupMembers.has(row.pid) &&
        sameStart(row.pid, starts, currentStarts)
      ) {
        verifiedChildren.add(row.pid);
      }
    }
  }
  const killTargets = [
    ...(sameGroup ? [-pid] : []),
    ...(rootAlive ? [pid] : []),
    ...verifiedChildren,
  ];
  for (const target of killTargets) {
    ops.signal(target, "SIGKILL");
  }
}

function sameStart(
  pid: number,
  before: Map<number, number | null>,
  after: Map<number, number | null>,
): boolean {
  const start = before.get(pid);
  return start != null && start === after.get(pid);
}

function parsePosixIdentities(output: string): PosixProcessEntry[] {
  return output.split(/\r?\n/).flatMap((line) => {
    const match =
      /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(?:(\S+)\s+)?(\w{3}\s+\w{3}\s+\d+\s+[\d:]+\s+\d{4})\s*$/.exec(
        line,
      );
    if (!match) return [];
    const ms = Date.parse(match[5] ?? "");
    return [
      {
        pid: Number(match[1]),
        ppid: Number(match[2]),
        pgid: Number(match[3]),
        sessionId: match[4] && !/^(?:0x)?0+$|^-$/i.test(match[4]) ? match[4] : null,
        startedAt: Number.isFinite(ms) ? ms : null,
      },
    ];
  });
}

function posixProcessIdentities(): Promise<PosixProcessEntry[]> {
  if (process.platform === "linux") return linuxProcessIdentities();
  return exec("ps", ["-A", "-ww", "-o", "pid=,ppid=,pgid=,sess=,lstart="]).then(
    parsePosixIdentities,
  );
}

/**
 * When a process CodeDen spawned was alive: from `startedAt` (taken just before it was
 * spawned) until `endedAt`, once its exit has been seen. It tells what that process started
 * from what an earlier process with the same pid did (`treeIn`).
 */
export interface ProcessLife {
  startedAt: number;
  endedAt?: number;
}

/**
 * Kill a process CodeDen spawned and everything it started, also when it has already exited.
 * - Windows: the children of an exited process keep its pid as their parent id, so they are
 *   still found, and pids are reused, so they are told apart from an earlier process's by start
 *   time (`treeIn` with `life`). The process, if it still runs, is ended first, then each one
 *   found on its own: never `taskkill /T`, which follows parent ids without that check.
 * - POSIX: such children are adopted by init, so the process must have been spawned as a
 *   process-group leader (`detached`): its tree is killed, then its group, which outlives the
 *   leader. (A descendant that started a session of its own after its parent exited can't be
 *   found there.)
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
  const beforeRows = await ops.table().catch(() => null);
  const from = life.startedAt - CLOCK_SLACK_MS;
  if (!beforeRows) {
    if (life.endedAt === undefined && ops.isAlive(pid)) {
      await ops.killTree(
        pid,
        graceMs,
        (rootAlive, startedAt) => !rootAlive || (startedAt !== null && startedAt >= from),
      );
    }
    return;
  }
  const beforeStarts = new Map(beforeRows.map((row) => [row.pid, row.startedAt]));
  const rootRow = beforeRows.find((row) => row.pid === pid);
  const rootIsOurs =
    life.endedAt === undefined &&
    rootRow !== undefined &&
    rootRow.startedAt !== null &&
    rootRow.startedAt >= from;
  const rootIsGroupLeader = rootIsOurs && rootRow.pgid === pid;
  const rootSession = rootIsGroupLeader ? (rootRow.sessionId ?? null) : null;
  const reusedLeader = rootRow !== undefined && !rootIsOurs && rootRow.pgid === pid;
  const descendants = rootIsOurs
    ? treeIn(beforeRows, pid, {
        checkStarts: true,
        root: { startedAt: rootRow.startedAt as number, endedAt: Infinity },
        slackMs: 0,
      })
    : [];
  const originalGroupMembers = new Set<number>();
  if (!reusedLeader) {
    if (rootIsGroupLeader) {
      for (const row of beforeRows) {
        if (
          row.pgid === pid &&
          (row.sessionId ?? null) === rootSession &&
          row.startedAt !== null &&
          row.startedAt >= (rootRow.startedAt as number)
        ) {
          originalGroupMembers.add(row.pid);
        }
      }
    } else if (!rootIsOurs) {
      const orphanUntil = life.endedAt ?? ops.now();
      for (const row of beforeRows) {
        if (
          row.pid !== pid &&
          row.pgid === pid &&
          row.startedAt !== null &&
          row.startedAt >= from &&
          row.startedAt <= orphanUntil
        ) {
          originalGroupMembers.add(row.pid);
        }
      }
    }
  }
  const memberTargets = new Set<number>(descendants);
  for (const memberPid of originalGroupMembers) {
    if (memberPid === pid) continue;
    memberTargets.add(memberPid);
    for (const child of treeIn(beforeRows, memberPid, { checkStarts: true, slackMs: 0 })) {
      memberTargets.add(child);
    }
  }
  memberTargets.delete(pid);
  if (rootIsOurs) {
    await ops.killTree(
      pid,
      graceMs,
      (rootAlive, startedAt) => !rootAlive || startedAt === rootRow.startedAt,
    );
  }
  await Promise.all(
    [...memberTargets].map((memberPid) => {
      const memberStart = beforeStarts.get(memberPid) ?? null;
      return ops.killTree(
        memberPid,
        graceMs,
        (alive, startedAt) => !alive || (memberStart !== null && startedAt === memberStart),
      );
    }),
  );
  if (!rootIsGroupLeader) return;
  const afterRows = await ops.table().catch(() => null);
  if (!afterRows) return;
  const afterStarts = new Map(afterRows.map((row) => [row.pid, row.startedAt]));
  const currentRoot = afterRows.find((row) => row.pid === pid);
  const currentGroup = afterRows.filter((row) => row.pgid === pid);
  if (currentGroup.length === 0) return;
  const sameGroup = currentRoot
    ? currentRoot.pgid === pid &&
      currentRoot.startedAt === rootRow.startedAt &&
      (currentRoot.sessionId ?? null) === rootSession
    : rootSession !== null &&
      currentGroup.every((row) => (row.sessionId ?? null) === rootSession) &&
      currentGroup.some(
        (row) => originalGroupMembers.has(row.pid) && sameStart(row.pid, beforeStarts, afterStarts),
      );
  if (sameGroup) ops.killGroup(pid);
}

/** What `killTreeAndOrphans` does to processes; tests pass fakes. */
export interface TreeOps {
  platform: NodeJS.Platform;
  /** The system's process table. */
  table: () => Promise<PosixProcessEntry[]>;
  isAlive: (pid: number) => boolean;
  now: () => number;
  /** POSIX: `killTree`. */
  killTree: (
    pid: number,
    graceMs: number,
    verify?: (rootAlive: boolean, startedAt: number | null) => boolean,
  ) => Promise<void>;
  /** End this one process (Windows). */
  killProcess: (pid: number) => void;
  /** `SIGKILL` the process group led by `pid`, if it still exists. */
  killGroup: (pid: number) => void;
}

const systemTreeOps: TreeOps = {
  platform: process.platform,
  table: () => (isWindows ? processRows() : posixProcessIdentities()),
  isAlive,
  now: () => Date.now(),
  killTree: (pid, graceMs, verify) => killTree(pid, graceMs, verify),
  killProcess,
  killGroup: (pid) => {
    try {
      process.kill(-pid, "SIGKILL");
    } catch {
      // the group is gone
    }
  },
};

/** End one process, and nothing it started (on Windows, `TerminateProcess`). */
export function killProcess(pid: number): void {
  try {
    process.kill(pid, "SIGKILL");
  } catch {
    // already gone
  }
}

/** A process in the table: its parent, and when it started (ms since the epoch) where known. */
export interface ProcessEntry {
  pid: number;
  ppid: number;
  startedAt: number | null;
}

/**
 * Parse `pid ppid [startedAt]` lines (Windows adds the start time in ms since the epoch; `ps`
 * prints only the two ids).
 */
export function parseProcessRows(output: string): ProcessEntry[] {
  return output.split(/\r?\n/).flatMap((line) => {
    const match = /^\s*(\d+)\s+(\d+)(?:\s+(\d+))?\s*$/.exec(line);
    if (!match) return [];
    const startedAt = match[3] === undefined ? null : Number(match[3]);
    return [{ pid: Number(match[1]), ppid: Number(match[2]), startedAt }];
  });
}

/** Parse `pid ppid` lines into a parent -> children map. */
export function parseProcessTable(output: string): Map<number, number[]> {
  const children = new Map<number, number[]>();
  for (const { pid, ppid } of parseProcessRows(output)) {
    if (pid === ppid) continue;
    children.set(ppid, [...(children.get(ppid) ?? []), pid]);
  }
  return children;
}

/** Every process with its parent (and, on Windows, its start time). */
async function processRows(): Promise<ProcessEntry[]> {
  const output = isWindows
    ? await exec("powershell.exe", [
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        'Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,CreationDate | ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $(if ($_.CreationDate) { ([DateTimeOffset]$_.CreationDate).ToUnixTimeMilliseconds() })" }',
      ])
    : await exec("ps", ["-A", "-o", "pid=,ppid="]);
  return parseProcessRows(output);
}

/**
 * The start time the system reports for a process may be up to a clock tick earlier than the
 * spawn time taken in Node just before it (never later than its parent's exit, which Node sees
 * after the fact).
 */
const CLOCK_SLACK_MS = 1_000;

/**
 * The descendants of `rootPid` in `rows` (children, grandchildren, ...), breadth first.
 *
 * With `checkStarts` (Windows), parent ids are checked against start times. A process there
 * keeps the pid of a parent that exited, and pids are reused, so the processes naming a pid as
 * their parent may have been started by an earlier process that had it. A child counts only
 * when it started after its parent: for the root, during `root` (its life), or without it after
 * the root's own start in the table; below that, after its parent's start. One whose start time
 * is unknown doesn't count. Elsewhere orphans get a new parent, so parent ids are taken as is.
 */
export function treeIn(
  rows: readonly ProcessEntry[],
  rootPid: number,
  opts: { checkStarts: boolean; root?: ProcessLife; slackMs?: number },
): number[] {
  const children = new Map<number, ProcessEntry[]>();
  for (const row of rows) {
    if (row.pid === row.ppid) continue;
    children.set(row.ppid, [...(children.get(row.ppid) ?? []), row]);
  }
  /** For each process found: the earliest and latest start a child of it may have. */
  const window = new Map<number, { from: number; until: number }>();
  if (opts.checkStarts) {
    const life = opts.root;
    const from = life
      ? life.startedAt - (opts.slackMs ?? CLOCK_SLACK_MS)
      : rows.find((r) => r.pid === rootPid)?.startedAt;
    if (from === undefined || from === null) return [];
    window.set(rootPid, { from, until: life?.endedAt ?? Infinity });
  }
  const out: number[] = [];
  const seen = new Set<number>([rootPid]);
  const queue = [rootPid];
  while (queue.length > 0) {
    const pid = queue.shift() as number;
    const bounds = window.get(pid);
    for (const child of children.get(pid) ?? []) {
      if (seen.has(child.pid)) continue;
      if (opts.checkStarts) {
        const started = child.startedAt;
        if (!bounds || started === null || started < bounds.from || started > bounds.until)
          continue;
        window.set(child.pid, { from: started, until: Infinity });
      }
      seen.add(child.pid);
      out.push(child.pid);
      queue.push(child.pid);
    }
  }
  return out;
}

/**
 * All descendants of `rootPid` (children, grandchildren, ...), breadth first. On Windows they
 * are checked against start times (`treeIn`): pass `life` for a process that may have exited.
 */
export async function listDescendants(rootPid: number, life?: ProcessLife): Promise<number[]> {
  return treeIn(await processRows(), rootPid, { checkStarts: isWindows, root: life });
}
