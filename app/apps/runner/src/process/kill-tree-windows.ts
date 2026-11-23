import type { ConfirmTreeOptions, KillTreeOps, VerifyProcess } from "./kill-tree";
import { hasPending, type ProcessEntry, sameProcessStart, treeIn } from "./tree-inventory";
import { possibleWindowsSurvivors } from "./windows-census";
import {
  WINDOWS_TREE_TIMEOUT_MS,
  windowsAncestryRows,
  windowsCreationMicroseconds,
  windowsStartTime,
} from "./windows-process";

interface WindowsDeadline {
  expiresAt: number;
  remaining: () => number;
}

export async function killWindowsTree(
  pid: number,
  ops: KillTreeOps,
  verify?: VerifyProcess,
  confirm?: ConfirmTreeOptions,
  windowsDeadline?: number,
): Promise<false | undefined> {
  const beforeObservedAt = ops.now();
  const clock = ops.windowsNow ?? ops.now;
  const expiresAt = Math.min(
    windowsDeadline ?? Infinity,
    clock() + (confirm?.waitForTreeMs ?? WINDOWS_TREE_TIMEOUT_MS),
  );
  const deadline = { expiresAt, remaining: () => expiresAt - clock() };
  if (confirm) return confirmWindowsTree(pid, ops, deadline, confirm, verify);
  const beforeRows = await readInventory(ops, deadline);
  const root = beforeRows?.find((row) => row.pid === pid);
  if (!beforeRows || !root || root.startedAt === null || !ops.isAlive(pid)) return;
  if (verify?.(true, root.startedAt, root) === false) return;
  const endedAt = await endProcess(ops, root, deadline);
  if (endedAt === null) return;
  const afterObservedAt = ops.now();
  const afterRows = await readInventory(ops, deadline);
  if (!afterRows) return;
  const before = new Map(beforeRows.map((row) => [row.pid, row]));
  const after = new Map(afterRows.map((row) => [row.pid, row]));
  const afterRoot = after.get(pid);
  if (verify?.(ops.isAlive(pid), afterRoot?.startedAt ?? null, afterRoot) === false) return;
  const life = { startedAt: startTime(root), endedAt };
  const beforeDescendants = treeIn(windowsAncestryRows(beforeRows), pid, {
    checkStarts: true,
    root: life,
    slackMs: 0,
    observedAt: beforeObservedAt,
  });
  const afterDescendants = treeIn(windowsAncestryRows(afterRows), pid, {
    checkStarts: true,
    root: life,
    slackMs: 0,
    observedAt: afterObservedAt,
  });
  const targets = new Set([
    ...afterDescendants.filter(
      (child) => !before.has(child) || sameProcessStart(before.get(child), after.get(child)),
    ),
    ...beforeDescendants.filter((child) => sameProcessStart(before.get(child), after.get(child))),
  ]);
  for (const child of targets) {
    if (deadline.remaining() <= 0) return;
    const target = after.get(child);
    if (target && ops.isAlive(child)) await endProcess(ops, target, deadline);
  }
}

async function confirmWindowsTree(
  pid: number,
  ops: KillTreeOps,
  deadline: WindowsDeadline,
  confirm: ConfirmTreeOptions,
  verify?: VerifyProcess,
): Promise<false | undefined> {
  const previous = confirm.cleanup?.previous;
  let observedAt = ops.now();
  const verifiedRoot = confirm.verifiedRoot;
  const expected =
    previous?.root ??
    (verifiedRoot && {
      pid: verifiedRoot.pid,
      ppid: verifiedRoot.ppid,
      startedAt: verifiedRoot.startedAt,
      windowsCreationTime: verifiedRoot.windowsCreationTime,
    });
  let rootObservedAt = previous?.rootObservedAt ?? observedAt;
  let rootEndedAt = previous?.rootEndedAt;
  const queriedExits = new Set<string>();
  const descendantExits = new Map<string, number>();
  let windowsRootTerminationRequested = previous?.windowsRootTerminationRequested;
  const verifiedPrevious = windowsRootTerminationRequested || rootEndedAt !== undefined;
  const known = new Map(verifiedPrevious ? previous?.known.map((row) => [identity(row), row]) : []);
  const unverified = new Set(verifiedPrevious ? previous?.windowsUnverified : []);
  let censusUnverified = new Set(previous?.windowsCensusUnverified);
  const save = (root: ProcessEntry) =>
    confirm.cleanup?.save({
      platform: "win32",
      root,
      known: [...known.values()],
      rootObservedAt,
      rootEndedAt,
      windowsRootTerminationRequested,
      windowsUnverified: [...unverified],
      ...(censusUnverified.size > 0 ? { windowsCensusUnverified: [...censusUnverified] } : {}),
    });
  if (expected && !previous) {
    if (
      expected.pid !== pid ||
      expected.startedAt === null ||
      verify?.(ops.isAlive(pid), expected.startedAt, expected) === false
    )
      return false;
    known.set(identity(expected), expected);
    save(expected);
  }
  let rootGoneBeforeInventory = !ops.isAlive(pid);
  let sawEmptyRecoveryInventory = false;
  let rows = await readInventory(ops, deadline);
  const root = expected ?? rows?.find((row) => row.pid === pid);
  if (!rows || !root || root.startedAt === null) return false;
  known.set(identity(root), root);
  const checkCensus = (current: ReadonlyMap<number, ProcessEntry>) => {
    const possible = possibleWindowsSurvivors(current, root, known.values(), rootEndedAt);
    for (const candidate of censusUnverified) {
      if (!current.has(candidate) && ops.isAlive(candidate)) possible.add(candidate);
    }
    censusUnverified = possible;
  };
  const collect = (
    inventory: readonly ProcessEntry[],
    at: number,
    rechecked?: ReadonlyMap<number, ProcessEntry>,
    missingParents?: Set<ProcessEntry>,
  ) =>
    collectDescendants(inventory, known, unverified, root, {
      observedAt: at,
      rootObservedAt,
      rootEndedAt,
      rechecked,
      descendantExits,
      missingParents,
    });
  for (;;) {
    if (deadline.remaining() <= 0) return false;
    const current = new Map(rows.map((row) => [row.pid, row]));
    const currentRoot = current.get(pid);
    const sameRoot = sameProcessStart(root, currentRoot);
    const pidAlive = ops.isAlive(pid);
    const canRecover = windowsRootTerminationRequested || rootEndedAt !== undefined;
    const rootGone =
      (!pidAlive && (!currentRoot || (sameRoot && canRecover))) ||
      isLaterWindowsProcess(root, currentRoot);
    if (
      verify?.(!rootGone && pidAlive, currentRoot?.startedAt ?? null, currentRoot) === false ||
      (!rootGone && !sameRoot)
    )
      return false;

    if (!rootGone) {
      if (rootEndedAt !== undefined) return false;
      const firstRows = rows;
      const firstObservedAt = observedAt;
      const checkedAt = ops.now();
      let rootRecheckedAt = observedAt;
      if (checkedAt < firstObservedAt || checkedAt < rootObservedAt) return false;
      if (ops.signalTable) {
        if (deadline.remaining() <= 0) return false;
        const checked = await ops.signalTable([pid], deadline.expiresAt).catch(() => null);
        const checkedRoot = checked?.find((row) => row.pid === pid);
        if (
          !checked ||
          deadline.remaining() <= 0 ||
          ops.now() < checkedAt ||
          !sameProcessStart(root, checkedRoot) ||
          !ops.isAlive(pid) ||
          verify?.(true, checkedRoot?.startedAt ?? null, checkedRoot) === false
        )
          return false;
        const recheckedAt = checkedRoot?.observedAt;
        rootRecheckedAt =
          recheckedAt !== undefined &&
          recheckedAt >= checkedAt &&
          Math.floor(recheckedAt) <= ops.now()
            ? recheckedAt
            : checkedAt;
        rows = checked;
        observedAt = checkedAt;
      }
      rootObservedAt = Math.max(rootObservedAt, rootRecheckedAt);
      collect(firstRows, firstObservedAt, new Map(rows.map((row) => [row.pid, row])));
      if (firstRows !== rows) collect(rows, observedAt);
      checkCensus(current);
      if (firstRows !== rows) checkCensus(new Map(rows.map((row) => [row.pid, row])));
      if (root.windowsCreationTime) windowsRootTerminationRequested = true;
      save(root);
      if (deadline.remaining() <= 0) return false;
      const requestedAt = ops.now();
      const exit = await endProcess(ops, root, deadline);
      if (exit === null || exit < rootObservedAt || ops.now() < requestedAt) return false;
      rootEndedAt = exit;
      if (firstRows !== rows) collect(firstRows, firstObservedAt);
      collect(rows, observedAt);
      save(root);
    } else if (!canRecover) {
      for (const row of previous?.known ?? []) known.set(identity(row), row);
      for (const child of previous?.windowsUnverified ?? []) unverified.add(child);
      collectDescendants(rows, known, unverified, root, {
        observedAt,
        rootObservedAt: observedAt,
        checkUnverifiedParentStarts: false,
      });
      const mayStillBeAlive = (candidate: number) =>
        current.has(candidate) || ops.isAlive(candidate);
      const descendants = [...known.values()].filter((row) => row.pid !== pid);
      checkCensus(current);
      if (
        censusUnverified.size > 0 ||
        [...unverified].some(mayStillBeAlive) ||
        hasPending(descendants, current, mayStillBeAlive)
      ) {
        save(root);
        return false;
      }
      if (rootGoneBeforeInventory) return deadline.remaining() <= 0 ? false : undefined;
      rootGoneBeforeInventory = true;
    } else {
      const missingParents = new Set<ProcessEntry>();
      collect(rows, observedAt, undefined, missingParents);
      if (
        unverified.size > 0 &&
        rootEndedAt === undefined &&
        !pidAlive &&
        !queriedExits.has(identity(root))
      ) {
        missingParents.add(root);
      }
      for (const parent of missingParents) {
        const key = identity(parent);
        if (queriedExits.has(key)) continue;
        queriedExits.add(key);
        const lastSeen =
          parent.pid === pid ? rootObservedAt : (parent.observedAt ?? startTime(parent));
        const exit = await ops
          .windowsProcessExitTime?.(parent, deadline.expiresAt)
          .catch(() => null);
        if (deadline.remaining() <= 0) return false;
        if (exit == null || exit < lastSeen || Math.floor(exit) > ops.now()) continue;
        if (parent.pid === pid) {
          rootEndedAt = exit;
        } else {
          descendantExits.set(key, exit);
          known.set(key, { ...parent, observedAt: exit });
        }
      }
      if (missingParents.size > 0) collect(rows, observedAt);
      const mayStillBeAlive = (candidate: number) =>
        current.has(candidate) || ops.isAlive(candidate);
      for (const child of unverified) if (!mayStillBeAlive(child)) unverified.delete(child);
      checkCensus(current);
      save(root);
      if (deadline.remaining() <= 0) return false;
      const descendants = [...known.values()].filter((row) => row.pid !== pid);
      const empty =
        !sameRoot &&
        unverified.size === 0 &&
        censusUnverified.size === 0 &&
        !hasPending(descendants, current, mayStillBeAlive);
      if (empty && sawEmptyRecoveryInventory) return;
      sawEmptyRecoveryInventory = empty;
      const targets = descendants.filter(
        (row) => sameProcessStart(row, current.get(row.pid)) && ops.isAlive(row.pid),
      );
      for (const row of targets) {
        if (verify?.(false, null) === false) return false;
        const exit = await endProcess(ops, row, deadline);
        if (exit === null) {
          if (deadline.remaining() <= 0) return false;
          continue;
        }
        const key = identity(row);
        descendantExits.set(key, exit);
        known.set(key, { ...row, observedAt: exit });
        save(root);
      }
      const remaining = deadline.remaining();
      if (remaining <= 0) return false;
      if (!empty) await ops.sleep(Math.min(250, remaining));
    }
    observedAt = ops.now();
    rows = await readInventory(ops, deadline);
    if (!rows) return false;
  }
}

function isLaterWindowsProcess(root: ProcessEntry, current?: ProcessEntry): boolean {
  const priorCreation = root.windowsCreationTime;
  const currentCreation = current?.windowsCreationTime;
  return (
    !!priorCreation &&
    !!currentCreation &&
    windowsCreationMicroseconds(currentCreation) > windowsCreationMicroseconds(priorCreation)
  );
}

function collectDescendants(
  rows: readonly ProcessEntry[],
  known: Map<string, ProcessEntry>,
  unverified: Set<number>,
  root: ProcessEntry,
  evidence: {
    observedAt: number;
    rootObservedAt: number;
    rootEndedAt?: number;
    rechecked?: ReadonlyMap<number, ProcessEntry>;
    checkUnverifiedParentStarts?: boolean;
    descendantExits?: ReadonlyMap<string, number>;
    missingParents?: Set<ProcessEntry>;
  },
): void {
  const {
    observedAt,
    rootObservedAt,
    rootEndedAt,
    rechecked,
    checkUnverifiedParentStarts = true,
    descendantExits,
    missingParents,
  } = evidence;
  const children = new Map<number, ProcessEntry[]>();
  const current = new Map(rows.map((row) => [row.pid, row]));
  for (const row of rows) {
    if (row.pid <= 1 || row.pid === row.ppid || row.pid === root.pid) continue;
    const siblings = children.get(row.ppid) ?? [];
    siblings.push(row);
    children.set(row.ppid, siblings);
  }
  const queue = [...known.values()];
  for (const parent of queue) {
    const from = startTime(parent);
    const replacement = current.get(parent.pid);
    const present = sameProcessStart(parent, replacement);
    if (rechecked && (!present || !sameProcessStart(parent, rechecked.get(parent.pid)))) continue;
    const exit = parent.pid === root.pid ? rootEndedAt : descendantExits?.get(identity(parent));
    const until =
      exit ??
      (parent.pid === root.pid
        ? rootObservedAt
        : Math.max(parent.observedAt ?? from, present ? observedAt : from));
    if (parent.pid !== root.pid && present && exit === undefined)
      known.set(identity(parent), { ...parent, observedAt: until });
    for (const child of children.get(parent.pid) ?? []) {
      const start = startTime(child);
      if (start < from) continue;
      const key = identity(child);
      if (known.has(key)) {
        unverified.delete(child.pid);
        continue;
      }
      if (child.startedAt === null) {
        unverified.add(child.pid);
        continue;
      }
      const fromReplacement = replacement && !present && start >= startTime(replacement);
      if (fromReplacement || (exit !== undefined && start > exit)) {
        if (exit !== undefined) unverified.delete(child.pid);
        continue;
      }
      if (start > until) {
        unverified.add(child.pid);
        if (parent.pid !== root.pid && !present) missingParents?.add(parent);
        continue;
      }
      known.set(key, { ...child, observedAt });
      unverified.delete(child.pid);
      queue.push(child);
    }
  }
  for (const pid of unverified) {
    const parent = current.get(pid);
    for (const child of children.get(pid) ?? []) {
      if (
        !known.has(identity(child)) &&
        !(
          checkUnverifiedParentStarts &&
          parent?.startedAt != null &&
          startTime(child) < startTime(parent)
        )
      )
        unverified.add(child.pid);
    }
  }
}

function identity(row: ProcessEntry): string {
  return `${row.pid}:${row.windowsCreationTime ?? row.startedAt}`;
}

function startTime(row: ProcessEntry): number {
  return windowsStartTime(row) ?? Infinity;
}

async function readInventory(
  ops: KillTreeOps,
  deadline: WindowsDeadline,
): Promise<ProcessEntry[] | null> {
  if (deadline.remaining() <= 0) return null;
  const rows = await ops.windowsTable(deadline.expiresAt).catch(() => null);
  return deadline.remaining() > 0 ? rows : null;
}

async function endProcess(
  ops: KillTreeOps,
  row: ProcessEntry,
  deadline: WindowsDeadline,
): Promise<number | null> {
  if (deadline.remaining() <= 0) return null;
  const exitedAt = await ops.terminateWindowsProcess?.(row, deadline.expiresAt).catch(() => null);
  return deadline.remaining() > 0 ? (exitedAt ?? null) : null;
}
