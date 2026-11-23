import { killWindowsTree } from "./kill-tree-windows";
import {
  hasPending,
  type PosixProcessEntry,
  type ProcessEntry,
  posixProcessIdentities,
  processRows,
  samePosixIdentity,
  sameProcessInstance,
  treeIn,
} from "./tree-inventory";
import { terminateWindowsProcess } from "./windows-process";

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
  windowsUnverified?: number[];
  sessionObservedAt?: number;
}

export interface ConfirmTreeOptions {
  ops?: KillTreeOps;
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
  sleep: (ms: number) => Promise<void>;
  windowsTable: () => Promise<ProcessEntry[]>;
  posixTable: () => Promise<PosixProcessEntry[]>;
  signalTable?: (pids: readonly number[]) => Promise<PosixProcessEntry[]>;
  terminateWindowsProcess?: (row: ProcessEntry) => Promise<number | null>;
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
  signalTable: (pids) => (isWindows ? processRows() : posixProcessIdentities(pids)),
  terminateWindowsProcess,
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
  const confirm = opts && "waitForTreeMs" in opts ? opts : undefined;
  const previous = confirm?.cleanup?.previous;
  if (
    confirm &&
    (pid <= 1 || (previous && (previous.platform === "win32") !== (ops.platform === "win32")))
  )
    return false;
  if (!previous && !ops.isAlive(pid) && !(ops.platform === "win32" && confirm?.verifiedRoot))
    return confirm ? false : undefined;
  if (ops.platform === "win32") return killWindowsTree(pid, ops, verify, confirm);

  const beforeObservedAt = ops.now();
  let rootObservedAt = previous?.rootObservedAt ?? beforeObservedAt;
  const rows = await ops.posixTable().catch(() => null);
  if (!rows) return confirm ? false : undefined;
  const before = new Map(rows.map((row) => [row.pid, row]));
  const rootRow = previous?.root ?? before.get(pid);
  const rootStart = rootRow?.startedAt ?? null;
  if (rootStart === null || !rootRow) return confirm ? false : undefined;
  const ownsGroup = rootRow.pgid === pid && rootRow.sessionLeader && rootRow.sessionId != null;
  const inSession = (row: PosixProcessEntry) => row.sessionId === rootRow.sessionId;
  const matches = (before?: PosixProcessEntry, after?: PosixProcessEntry) =>
    confirm && (ops.platform !== "linux" || before?.processInstance)
      ? sameProcessInstance(before, after)
      : samePosixIdentity(before, after);
  const known = new Map(previous?.known.map((row) => [row.pid, row]));
  let sessionObservedAt = previous?.sessionObservedAt;
  const save = () =>
    confirm?.cleanup?.save({
      root: rootRow,
      known: [...known.values()],
      rootObservedAt,
      sessionObservedAt,
    });
  let deadline = ops.now();
  if (!previous) {
    if (!ops.isAlive(pid) || verify?.(true, rootStart, rootRow) === false)
      return confirm ? false : undefined;
    rootObservedAt = rootRow.observedAt ?? beforeObservedAt;
    const eligible = confirm
      ? rows.filter((row) => row.pid === pid || bornBy(row, rootObservedAt))
      : rows;
    const descendants = treeIn(eligible, pid, {
      checkStarts: true,
      slackMs: 0,
      observedAt: confirm ? beforeObservedAt : undefined,
    });
    const groupMembers = rows.filter((row) => row.pid !== pid && row.pgid === pid);
    const candidates = confirm ? eligible.filter((row) => row.pid !== pid) : groupMembers;
    const knownMembers = ownsGroup
      ? candidates.filter(
          (row) => inSession(row) && row.startedAt !== null && row.startedAt >= rootStart,
        )
      : [];
    const targets = new Set(
      [pid, ...descendants, ...knownMembers.map((row) => row.pid)].filter((id) => id > 1),
    );
    for (const row of rows) if (targets.has(row.pid)) known.set(row.pid, row);
    let signalRows = before;
    if (confirm && ops.signalTable) {
      const checkedAt = ops.now();
      const checked = await ops.signalTable([...targets]).catch(() => null);
      signalRows = new Map(checked?.map((row) => [row.pid, row]));
      const freshRoot = signalRows.get(pid);
      if (
        !samePosixIdentity(rootRow, freshRoot) ||
        !ops.isAlive(pid) ||
        verify?.(true, rootStart, freshRoot) === false
      ) {
        save();
        return false;
      }
      rootObservedAt = Math.max(rootObservedAt, freshRoot?.observedAt ?? checkedAt);
    }
    save();
    const termTargets = [...targets].filter(
      (id) => !confirm || (matches(before.get(id), signalRows.get(id)) && ops.isAlive(id)),
    );
    const canSignalGroup =
      ownsGroup &&
      signalRows.get(pid)?.pgid === pid &&
      groupMembers.every(
        (row) =>
          inSession(row) &&
          termTargets.includes(row.pid) &&
          signalRows.get(row.pid)?.sessionId === rootRow.sessionId,
      );
    for (const target of canSignalGroup
      ? [-pid, ...termTargets.filter((id) => signalRows.get(id)?.pgid !== pid)]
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
  let currentRows = previous ? rows : null;
  for (;;) {
    const observedAt = currentRows ? beforeObservedAt : ops.now();
    currentRows ??= await ops.posixTable().catch(() => null);
    if (!currentRows) {
      if (confirm && ownsGroup && ops.signalTable) {
        const checkedAt = ops.now();
        const anchors = await ops.signalTable([...known.keys()]).catch(() => []);
        for (const row of anchors) {
          if (inSession(row) && matches(known.get(row.pid), row) && ops.isAlive(row.pid)) {
            sessionObservedAt = Math.max(
              sessionObservedAt ?? rootObservedAt,
              row.observedAt ?? checkedAt,
            );
          }
        }
        save();
      }
      return confirm ? false : undefined;
    }
    const current = new Map(currentRows.map((row) => [row.pid, row]));
    const currentRoot = current.get(pid);
    const rootAlive = ops.isAlive(pid);
    if (
      verify?.(rootAlive, currentRoot?.startedAt ?? null, currentRoot) === false ||
      ((rootAlive || currentRoot) && !samePosixIdentity(rootRow, currentRoot))
    )
      return confirm ? false : undefined;
    const verified = new Set(
      [...known]
        .filter(([id, row]) => matches(row, current.get(id)) && (!confirm || ops.isAlive(id)))
        .map(([id]) => id),
    );
    if (!rootAlive) verified.delete(pid);
    const add = (id: number) => {
      if (id <= 1) return;
      const observed = known.get(id) ?? before.get(id);
      const row = current.get(id);
      if (row && (!observed || matches(observed, row)) && (!confirm || ops.isAlive(id))) {
        verified.add(id);
      }
    };
    let latestSessionObservation = sessionObservedAt ?? rootObservedAt;
    for (const id of verified) {
      const row = current.get(id);
      if (!row || !inSession(row)) continue;
      latestSessionObservation = Math.max(latestSessionObservation, row.observedAt ?? observedAt);
    }
    if (confirm) {
      const ownedInstances = new Set(
        [...known.values()].map((row) => row.processInstance).filter((key) => key !== undefined),
      );
      for (const row of currentRows) {
        if (
          row.startedAt !== null &&
          row.parentInstance &&
          ownedInstances.has(row.parentInstance)
        ) {
          add(row.pid);
          if (verified.has(row.pid) && inSession(row)) {
            latestSessionObservation = Math.max(
              latestSessionObservation,
              row.observedAt ?? observedAt,
            );
          }
        }
      }
    }
    const sessionObservationAdvanced =
      ownsGroup && latestSessionObservation > (sessionObservedAt ?? rootObservedAt);
    if (sessionObservationAdvanced) sessionObservedAt = latestSessionObservation;
    if (confirm && ownsGroup) {
      for (const row of currentRows) {
        if (
          row.pid !== pid &&
          inSession(row) &&
          row.startedAt !== null &&
          row.startedAt >= rootStart &&
          row.startedAt <= latestSessionObservation
        ) {
          add(row.pid);
        }
      }
    }
    const parents = confirm ? [...verified] : rootAlive ? [pid] : [];
    for (const parent of parents) {
      for (const child of treeIn(currentRows, parent, {
        checkStarts: true,
        slackMs: 0,
        observedAt: confirm ? observedAt : undefined,
      }))
        add(child);
    }
    const size = known.size;
    for (const id of verified) {
      const row = current.get(id);
      if (row) known.set(id, row);
    }
    if (sessionObservationAdvanced || known.size !== size) save();
    if (confirm) {
      const pending = hasPending(known.values(), current, ops.isAlive);
      const sessionMembers = ownsGroup
        ? currentRows.filter(
            (row) =>
              row.pid !== pid &&
              inSession(row) &&
              (row.startedAt === null || row.startedAt >= rootStart),
          )
        : [];
      const sessionPresent = ownsGroup && (sessionMembers.length > 0 || ops.isGroupAlive(pid));
      if (!pending && !sessionPresent) return;
      if (
        !rootAlive &&
        sessionMembers.some((row) => ops.isAlive(row.pid) && !verified.has(row.pid)) &&
        !sessionMembers.some((row) => verified.has(row.pid))
      ) {
        for (const id of verified) if (!known.get(id)?.processInstance) verified.delete(id);
        if (verified.size === 0) return false;
      }
    }
    if (confirmationDeadline !== undefined && ops.now() >= confirmationDeadline) return false;
    if (ops.now() >= deadline || !confirm) {
      const sameGroup =
        rootAlive &&
        ownsGroup &&
        samePosixIdentity(rootRow, currentRoot) &&
        currentRows.every(
          (row) =>
            row.pgid !== pid || (row.sessionId === rootRow.sessionId && verified.has(row.pid)),
        );
      let fresh = [...verified].filter((id) => !killed.has(id));
      let signalRows = current;
      if (confirm && ops.signalTable && fresh.length > 0) {
        const checked = await ops
          .signalTable(fresh.includes(pid) ? fresh : [pid, ...fresh])
          .catch(() => null);
        if (!checked) return false;
        signalRows = new Map(checked.map((row) => [row.pid, row]));
        const liveRoot = signalRows.get(pid);
        const stillAlive = ops.isAlive(pid);
        if (
          verify?.(stillAlive, liveRoot?.startedAt ?? null, liveRoot) === false ||
          ((stillAlive || liveRoot) && !samePosixIdentity(rootRow, liveRoot))
        )
          return false;
        fresh = fresh.filter(
          (id) => matches(current.get(id), signalRows.get(id)) && ops.isAlive(id),
        );
      }
      const signalGroup =
        sameGroup &&
        fresh.includes(pid) &&
        signalRows.get(pid)?.pgid === pid &&
        currentRows.every(
          (row) =>
            row.pgid !== pid ||
            (fresh.includes(row.pid) && signalRows.get(row.pid)?.sessionId === rootRow.sessionId),
        );
      for (const target of signalGroup
        ? [-pid, ...fresh.filter((id) => signalRows.get(id)?.pgid !== pid)]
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

function bornBy(row: ProcessEntry, observedAt: number): boolean {
  return row.startedAt !== null && row.startedAt <= observedAt;
}

/** End one process, and nothing it started (on Windows, `TerminateProcess`). */
export function killProcess(pid: number): void {
  try {
    process.kill(pid, "SIGKILL");
  } catch {
    // already gone
  }
}
