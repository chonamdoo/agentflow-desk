import { type ChildProcess, execFile, execFileSync } from "node:child_process";
import {
  darwinProcessIdentities,
  darwinProcessIdentityAtSpawn,
  linuxProcessIdentities,
  linuxProcessIdentity,
  linuxProcessIdentityAtSpawn,
} from "./table";
import { windowsProcessRows } from "./windows-process";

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

export interface PosixProcessEntry extends ProcessEntry {
  pgid?: number | null;
  sessionId?: string | null;
  sessionLeader?: boolean;
  processInstance?: string;
  parentInstance?: string;
}

export function samePosixIdentity(before?: PosixProcessEntry, after?: PosixProcessEntry): boolean {
  return (
    sameProcessInstance(before, after) &&
    before?.pgid === after?.pgid &&
    before?.sessionId === after?.sessionId &&
    before?.sessionLeader === after?.sessionLeader
  );
}

export function sameProcessInstance(
  before?: PosixProcessEntry,
  after?: PosixProcessEntry,
): boolean {
  return (
    sameProcessStart(before, after) &&
    (before?.processInstance === undefined || before.processInstance === after?.processInstance)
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

export async function posixProcessIdentities(
  pids?: readonly number[],
): Promise<PosixProcessEntry[]> {
  if (pids?.length === 0) return [];
  if (process.platform === "linux") return linuxProcessIdentities(pids);
  if (process.platform === "darwin") return darwinProcessIdentities(pids);
  const selection = pids ? ["-p", pids.join(",")] : ["-A"];
  return exec("/bin/ps", [...selection, "-ww", "-o", POSIX_IDENTITY_COLUMNS]).then(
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
  posixIdentity?: PosixProcessEntry;
  windowsSpawnAlive?: () => boolean;
}

/** Capture a direct child's identity from the OS as soon as it is spawned. */
export function captureProcessLife(child: ChildProcess, startedAt: number): ProcessLife {
  const life: ProcessLife = { startedAt };
  child.once("exit", () => {
    life.endedAt = Date.now();
  });
  const pid = child.pid;
  if (pid !== undefined && child.exitCode === null && child.signalCode === null) {
    if (isWindows) {
      life.windowsSpawnAlive = () => childHandleIsAlive(child);
    } else {
      const identity = capturePosixProcess(pid);
      if (identity) life.posixIdentity = identity;
    }
  }
  return life;
}

function childHandleIsAlive(child: ChildProcess): boolean {
  const killed = child.killed;
  try {
    return child.kill(0);
  } catch {
    return false;
  } finally {
    Reflect.set(child, "killed", killed);
  }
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

/** A process in the table: its parent, and when it started (ms since the epoch) where known. */
export interface ProcessEntry {
  pid: number;
  ppid: number;
  startedAt: number | null;
  observedAt?: number;
  windowsCreationTime?: string;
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
export async function processRows(): Promise<ProcessEntry[]> {
  if (isWindows) return windowsProcessRows();
  return parseProcessRows(await exec("ps", ["-A", "-o", "pid=,ppid="]));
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
  opts: { checkStarts: boolean; root?: ProcessLife; slackMs?: number; observedAt?: number },
): number[] {
  const children = new Map<number, ProcessEntry[]>();
  for (const row of rows) {
    if (row.pid === row.ppid) continue;
    children.set(row.ppid, [...(children.get(row.ppid) ?? []), row]);
  }
  /** For each process found: the earliest and latest start a child of it may have. */
  const window = new Map<number, { from: number; until: number }>();
  const observedBy = (row?: ProcessEntry) =>
    opts.observedAt === undefined ? Infinity : (row?.observedAt ?? opts.observedAt);
  if (opts.checkStarts) {
    const life = opts.root;
    const root = rows.find((row) => row.pid === rootPid);
    const from = life ? life.startedAt - (opts.slackMs ?? CLOCK_SLACK_MS) : root?.startedAt;
    if (from === undefined || from === null) return [];
    window.set(rootPid, { from, until: life?.endedAt ?? observedBy(root) });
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
        window.set(child.pid, { from: started, until: observedBy(child) });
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
export function sameProcessStart(before?: ProcessEntry, after?: ProcessEntry): boolean {
  return (
    before?.startedAt != null &&
    before.pid === after?.pid &&
    before.startedAt === after.startedAt &&
    before.windowsCreationTime === after.windowsCreationTime
  );
}

export function hasPending(
  known: Iterable<ProcessEntry>,
  current: ReadonlyMap<number, ProcessEntry>,
  isAlive: (pid: number) => boolean,
): boolean {
  return [...known].some((row) => {
    const live = current.get(row.pid);
    return (live?.startedAt == null || sameProcessStart(row, live)) && isAlive(row.pid);
  });
}
