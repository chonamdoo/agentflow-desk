import { killPosixTree } from "./kill-tree-posix";
import { killWindowsTree } from "./kill-tree-windows";
import {
  type PosixProcessEntry,
  type ProcessEntry,
  posixProcessIdentities,
} from "./tree-inventory";
import {
  terminateWindowsProcess,
  windowsProcessExitTime,
  windowsProcessRows,
  windowsUptimeMs,
} from "./windows-process";

const isWindows = process.platform === "win32";

/** True when a process with this pid exists (EPERM still means it exists). */
export function isAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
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

export interface TreeCleanup {
  platform?: "win32";
  root: PosixProcessEntry;
  known: PosixProcessEntry[];
  rootObservedAt: number;
  rootEndedAt?: number;
  windowsRootTerminationRequested?: true;
  windowsUnverified?: number[];
  /** Live census candidates with unresolved ancestry. They block takeover and cannot be signaled. */
  windowsCensusUnverified?: number[];
  sessionObservedAt?: number;
}

interface KillTreeOptions {
  ops?: KillTreeOps;
  windowsDeadline?: number;
}

export interface ConfirmTreeOptions extends KillTreeOptions {
  waitForTreeMs: number;
  verifiedRoot?: ProcessEntry;
  cleanup?: {
    previous?: TreeCleanup;
    save: (state: TreeCleanup) => void;
  };
}

export type VerifyProcess = (
  rootAlive: boolean,
  startedAt: number | null,
  row?: PosixProcessEntry,
) => boolean;

export interface KillTreeOps {
  platform: NodeJS.Platform;
  isAlive: (pid: number) => boolean;
  isGroupAlive: (pgid: number) => boolean;
  now: () => number;
  windowsNow?: () => number;
  sleep: (ms: number) => Promise<void>;
  windowsTable: (deadline: number) => Promise<ProcessEntry[]>;
  posixTable: () => Promise<PosixProcessEntry[]>;
  signalTable?: (pids: readonly number[], deadline?: number) => Promise<PosixProcessEntry[]>;
  terminateWindowsProcess?: (row: ProcessEntry, deadline: number) => Promise<number | null>;
  windowsProcessExitTime?: (row: ProcessEntry, deadline: number) => Promise<number | null>;
  signal: (target: number, signal: NodeJS.Signals) => void;
}

const defaultKillTreeOps: KillTreeOps = {
  platform: process.platform,
  isAlive,
  isGroupAlive,
  now: () => Date.now(),
  windowsNow: windowsUptimeMs,
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  windowsTable: (deadline) => windowsProcessRows(undefined, deadline),
  posixTable: () => posixProcessIdentities(),
  signalTable: (pids, deadline) =>
    isWindows ? windowsProcessRows(undefined, deadline, pids[0]) : posixProcessIdentities(pids),
  terminateWindowsProcess,
  windowsProcessExitTime,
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
  opts?: KillTreeOptions,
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
  opts?: KillTreeOptions | ConfirmTreeOptions,
): Promise<false | undefined> {
  const ops = opts?.ops ?? defaultKillTreeOps;
  const confirm = opts && "waitForTreeMs" in opts ? opts : undefined;
  const previous = confirm?.cleanup?.previous;
  if (
    confirm &&
    (pid <= 1 || (previous && (previous.platform === "win32") !== (ops.platform === "win32")))
  )
    return false;
  if (!previous && !ops.isAlive(pid) && !(ops.platform === "win32" && confirm?.verifiedRoot))
    return confirm ? false : undefined;
  if (ops.platform === "win32")
    return killWindowsTree(pid, ops, verify, confirm, opts?.windowsDeadline);

  return killPosixTree(pid, graceMs, ops, verify, confirm);
}

/** End one process, and nothing it started (on Windows, `TerminateProcess`). */
export function killProcess(pid: number): void {
  try {
    process.kill(pid, "SIGKILL");
  } catch {
    // already gone
  }
}
