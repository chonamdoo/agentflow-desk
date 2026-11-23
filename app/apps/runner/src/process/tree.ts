import { type ChildProcess, execFile, execFileSync } from "node:child_process";
import {
  darwinProcessIdentities,
  darwinProcessIdentityAtSpawn,
  linuxProcessIdentities,
  linuxProcessIdentity,
  linuxProcessIdentityAtSpawn,
} from "./table";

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
    return (await linuxProcessIdentity(pid))?.startedAt ?? null;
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
  sessionLeader?: boolean;
}

export interface PosixTreeCleanup {
  root: PosixProcessEntry;
  known: PosixProcessEntry[];
  rootObservedAt: number;
  orphanedAt?: number;
}

interface ConfirmTreeOptions {
  ops?: KillTreeOps;
  waitForTreeMs: number;
  cleanup?: {
    previous?: PosixTreeCleanup;
    save: (state: PosixTreeCleanup) => void;
  };
}

type VerifyProcess = (
  rootAlive: boolean,
  startedAt: number | null,
  row?: PosixProcessEntry,
) => boolean;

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
 * - POSIX: signal verified processes. A group signal requires the root to lead its own session
 *   and its observed members to match. Send `SIGTERM` first, then escalate after `graceMs`.
 *   With `waitForTreeMs`, return false if the tree cannot be confirmed gone.
 */
export function killTree(
  pid: number,
  graceMs?: number,
  verify?: VerifyProcess,
  opts?: { ops?: KillTreeOps },
): Promise<undefined>;
export function killTree(
  pid: number,
  graceMs: number,
  verify: VerifyProcess | undefined,
  opts: ConfirmTreeOptions,
): Promise<false | undefined>;
export async function killTree(
  pid: number,
  graceMs = 2_000,
  verify?: VerifyProcess,
  opts?: { ops?: KillTreeOps } | ConfirmTreeOptions,
): Promise<false | undefined> {
  const ops = opts?.ops ?? defaultKillTreeOps;
  const confirm = opts && "waitForTreeMs" in opts && ops.platform !== "win32" ? opts : undefined;
  const previous = confirm?.cleanup?.previous;
  if (!previous && !ops.isAlive(pid)) return confirm ? false : undefined;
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

  const rootObservedAt = previous?.rootObservedAt ?? ops.now();
  const rows = await ops.posixTable().catch(() => null);
  if (!rows) return confirm ? false : undefined;
  const before = new Map(rows.map((row) => [row.pid, row]));
  const rootRow = previous?.root ?? before.get(pid);
  const rootStart = rootRow?.startedAt ?? null;
  if (rootStart === null || !rootRow) return confirm ? false : undefined;
  const ownsGroup = rootRow.pgid === pid && rootRow.sessionLeader && rootRow.sessionId != null;
  const inSession = (row: PosixProcessEntry) => row.sessionId === rootRow.sessionId;
  const known = new Map(previous?.known.map((row) => [row.pid, row]));
  let orphanedAt = previous?.orphanedAt;
  const save = () =>
    confirm?.cleanup?.save({
      root: rootRow,
      known: [...known.values()],
      rootObservedAt,
      orphanedAt,
    });
  let deadline = ops.now();
  if (!previous) {
    if (!ops.isAlive(pid) || verify?.(true, rootStart, rootRow) === false)
      return confirm ? false : undefined;
    const descendants = treeIn(rows, pid, { checkStarts: true, slackMs: 0 });
    const groupMembers = rows.filter((row) => row.pid !== pid && row.pgid === pid);
    const knownMembers = ownsGroup
      ? groupMembers.filter(
          (row) => inSession(row) && row.startedAt !== null && row.startedAt >= rootStart,
        )
      : [];
    const canSignalGroup = ownsGroup && knownMembers.length === groupMembers.length;
    const targets = new Set([pid, ...descendants, ...knownMembers.map((row) => row.pid)]);
    for (const row of rows) if (targets.has(row.pid)) known.set(row.pid, row);
    save();
    const termTargets = [...targets];
    for (const target of canSignalGroup
      ? [-pid, ...termTargets.filter((id) => before.get(id)?.pgid !== pid)]
      : termTargets) {
      ops.signal(target, "SIGTERM");
    }

    deadline = ops.now() + graceMs;
    while (!confirm && ops.now() < deadline) {
      if (!termTargets.some(ops.isAlive) && (!canSignalGroup || !ops.isGroupAlive(pid))) return;
      await ops.sleep(50);
    }
  }

  let confirmationDeadline: number | undefined;
  const killed = new Set<number>();
  let sawLiveRoot = !previous;
  let currentRows = previous ? rows : null;
  for (;;) {
    currentRows ??= await ops.posixTable().catch(() => null);
    if (!currentRows) return confirm ? false : undefined;
    const current = new Map(currentRows.map((row) => [row.pid, row]));
    const currentRoot = current.get(pid);
    const rootAlive = ops.isAlive(pid);
    if (
      verify?.(rootAlive, currentRoot?.startedAt ?? null, currentRoot) === false ||
      ((rootAlive || currentRoot) && !samePosixIdentity(rootRow, currentRoot))
    )
      return confirm ? false : undefined;
    sawLiveRoot ||= rootAlive;
    const verified = new Set(
      [...known].filter(([id, row]) => samePosixIdentity(row, current.get(id))).map(([id]) => id),
    );
    if (!rootAlive) verified.delete(pid);
    const add = (id: number) => {
      const observed = known.get(id) ?? before.get(id);
      const row = current.get(id);
      if (row && (!observed || samePosixIdentity(observed, row))) verified.add(id);
    };
    const continuousSession =
      rootAlive ||
      [...verified].some((id) => {
        const row = current.get(id);
        return row !== undefined && inSession(row);
      });
    const firstOrphanSnapshot = confirm && ownsGroup && !rootAlive && orphanedAt === undefined;
    if (firstOrphanSnapshot) orphanedAt = sawLiveRoot ? ops.now() + 1 : rootObservedAt;
    if (confirm && ownsGroup) {
      for (const row of currentRows) {
        if (
          row.pid !== pid &&
          inSession(row) &&
          row.startedAt !== null &&
          row.startedAt >= rootStart &&
          (continuousSession || (orphanedAt !== undefined && row.startedAt <= orphanedAt))
        ) {
          add(row.pid);
        }
      }
    }
    const parents = confirm ? [...verified] : rootAlive ? [pid] : [];
    for (const parent of parents) {
      for (const child of treeIn(currentRows, parent, { checkStarts: true, slackMs: 0 }))
        add(child);
    }
    const size = known.size;
    for (const id of verified) {
      const row = current.get(id);
      if (row) known.set(id, row);
    }
    if (firstOrphanSnapshot || known.size !== size) save();
    if (confirm) {
      const pending = [...known].some(([id, row]) => {
        const live = current.get(id);
        return (!live || live.startedAt === row.startedAt) && ops.isAlive(id);
      });
      const sessionPresent =
        ownsGroup &&
        (ops.isGroupAlive(pid) ||
          currentRows.some(
            (row) =>
              row.pid !== pid &&
              row.sessionId === rootRow.sessionId &&
              (row.startedAt === null || row.startedAt >= rootStart),
          ));
      if (!pending && !sessionPresent) return;
    }
    if (confirmationDeadline !== undefined && ops.now() >= confirmationDeadline) return false;
    if (ops.now() >= deadline || !confirm) {
      const sameGroup =
        rootAlive &&
        ownsGroup &&
        currentRows.every(
          (row) =>
            row.pgid !== pid || (row.sessionId === rootRow.sessionId && verified.has(row.pid)),
        );
      const fresh = [...verified].filter((id) => !killed.has(id));
      const signalGroup = sameGroup && fresh.includes(pid);
      for (const target of signalGroup
        ? [-pid, ...fresh.filter((id) => current.get(id)?.pgid !== pid)]
        : fresh) {
        ops.signal(target, "SIGKILL");
      }
      if (!confirm) return;
      for (const id of fresh) killed.add(id);
      confirmationDeadline ??= ops.now() + confirm.waitForTreeMs;
      if (ops.now() >= confirmationDeadline) return false;
    }
    await ops.sleep(250);
    currentRows = null;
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

export function samePosixIdentity(before?: PosixProcessEntry, after?: PosixProcessEntry): boolean {
  return (
    before !== undefined &&
    after !== undefined &&
    before.startedAt !== null &&
    before.startedAt === after.startedAt &&
    before.pgid === after.pgid &&
    before.sessionId === after.sessionId &&
    before.sessionLeader === after.sessionLeader
  );
}

function parsePosixIdentities(output: string): PosixProcessEntry[] {
  return output.split(/\r?\n/).flatMap((line) => {
    const match =
      /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(?:(\S+)\s+)?(\S+)\s+(\w{3}\s+\w{3}\s+\d+\s+[\d:]+\s+\d{4})\s*$/.exec(
        line,
      );
    if (!match) return [];
    const ms = Date.parse(match[6] ?? "");
    return [
      {
        pid: Number(match[1]),
        ppid: Number(match[2]),
        pgid: Number(match[3]),
        sessionId: match[4] && !/^(?:0x)?0+$|^-$/i.test(match[4]) ? match[4] : null,
        sessionLeader: match[5]?.includes("s") ?? false,
        startedAt: Number.isFinite(ms) ? ms : null,
      },
    ];
  });
}

const POSIX_IDENTITY_COLUMNS = "pid=,ppid=,pgid=,sess=,stat=,lstart=";

function posixProcessIdentities(): Promise<PosixProcessEntry[]> {
  if (process.platform === "linux") return linuxProcessIdentities();
  if (process.platform === "darwin") return darwinProcessIdentities();
  return exec("/bin/ps", ["-A", "-ww", "-o", POSIX_IDENTITY_COLUMNS]).then(parsePosixIdentities);
}

/**
 * When a process CodeDen spawned was alive: from `startedAt` (taken just before it was
 * spawned) until `endedAt`, once its exit has been seen. It tells what that process started
 * from what an earlier process with the same pid did (`treeIn`).
 */
export interface ProcessLife {
  startedAt: number;
  endedAt?: number;
  posixIdentity?: PosixProcessEntry;
}

/** Capture a direct child's identity from the OS as soon as it is spawned. */
export function captureProcessLife(child: ChildProcess, startedAt: number): ProcessLife {
  const life: ProcessLife = { startedAt };
  child.once("exit", () => {
    life.endedAt = Date.now();
  });
  const pid = child.pid;
  if (pid !== undefined && child.exitCode === null && child.signalCode === null) {
    const identity = capturePosixProcess(pid);
    if (identity) life.posixIdentity = identity;
  }
  return life;
}

/** Read a direct child's POSIX identity synchronously before Node can reap the child. */
export function capturePosixProcess(pid: number): PosixProcessEntry | undefined {
  if (isWindows || !Number.isSafeInteger(pid) || pid <= 1) return undefined;
  try {
    let row: PosixProcessEntry | null | undefined;
    if (process.platform === "linux") row = linuxProcessIdentityAtSpawn(pid);
    else if (process.platform === "darwin") row = darwinProcessIdentityAtSpawn(pid);
    else {
      const output = execFileSync("/bin/ps", ["-p", String(pid), "-o", POSIX_IDENTITY_COLUMNS], {
        encoding: "utf8",
        timeout: 1_000,
        env: { ...process.env, LC_ALL: "C" },
      });
      [row] = parsePosixIdentities(output);
    }
    if (row?.pid === pid && row.ppid === process.pid && row.startedAt !== null) return row;
  } catch {
    return undefined;
  }
}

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

/** The current POSIX descendants with their identities for later tree cleanup. */
export async function listPosixDescendants(rootPid: number): Promise<PosixProcessEntry[]> {
  const rows = await posixProcessIdentities();
  const pids = new Set(treeIn(rows, rootPid, { checkStarts: true }));
  return rows.filter((row) => pids.has(row.pid));
}
