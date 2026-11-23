import type { ConfirmTreeOptions, KillTreeOps, VerifyProcess } from "./kill-tree";
import { hasPending, type ProcessEntry, sameProcessStart, treeIn } from "./tree-inventory";
import { windowsAncestryRows, windowsStartTime } from "./windows-process";

export async function killWindowsTree(
  pid: number,
  ops: KillTreeOps,
  verify?: VerifyProcess,
  confirm?: ConfirmTreeOptions,
): Promise<false | undefined> {
  if (confirm) return confirmWindowsTree(pid, ops, confirm, verify);
  const beforeObservedAt = ops.now();
  const beforeRows = await ops.windowsTable().catch(() => null);
  const root = beforeRows?.find((row) => row.pid === pid);
  if (!beforeRows || !root || root.startedAt === null || !ops.isAlive(pid)) return;
  if (verify?.(true, root.startedAt, root) === false) return;
  const endedAt = await endProcess(ops, root);
  if (endedAt === null) return;
  const afterObservedAt = ops.now();
  const afterRows = await ops.windowsTable().catch(() => null);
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
    const target = after.get(child);
    if (target && ops.isAlive(child)) await endProcess(ops, target);
  }
}

async function confirmWindowsTree(
  pid: number,
  ops: KillTreeOps,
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
  const known = new Map(previous?.known.map((row) => [identity(row), row]));
  const unverified = new Set(previous?.windowsUnverified);
  let rootObservedAt = previous?.rootObservedAt ?? observedAt;
  let rootEndedAt = previous?.rootEndedAt;
  const save = (root: ProcessEntry) =>
    confirm.cleanup?.save({
      platform: "win32",
      root,
      known: [...known.values()],
      rootObservedAt,
      rootEndedAt,
      windowsUnverified: [...unverified],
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
  let rows = await ops.windowsTable().catch(() => null);
  const root = expected ?? rows?.find((row) => row.pid === pid);
  if (!rows || !root || root.startedAt === null) return false;
  known.set(identity(root), root);
  const deadline = ops.now() + confirm.waitForTreeMs;
  for (;;) {
    const current = new Map(rows.map((row) => [row.pid, row]));
    const currentRoot = current.get(pid);
    const rootAlive = ops.isAlive(pid);
    if (
      verify?.(rootAlive, currentRoot?.startedAt ?? null, currentRoot) === false ||
      ((rootAlive || currentRoot) && !sameProcessStart(root, currentRoot))
    )
      return false;

    if (rootAlive && rootEndedAt === undefined) {
      const observedThrough = ops.now();
      const firstRows = rows;
      const firstObservedAt = observedAt;
      collectDescendants(rows, known, unverified, root, observedAt, rootObservedAt);
      save(root);
      if (ops.signalTable) {
        const checkedAt = ops.now();
        const checked = await ops.signalTable([pid]).catch(() => null);
        const checkedRoot = checked?.find((row) => row.pid === pid);
        if (
          !checked ||
          !sameProcessStart(root, checkedRoot) ||
          !ops.isAlive(pid) ||
          verify?.(true, checkedRoot?.startedAt ?? null, checkedRoot) === false
        )
          return false;
        collectDescendants(rows, known, unverified, root, observedAt, observedThrough);
        rows = checked;
        observedAt = checkedAt;
      }
      rootObservedAt = Math.max(rootObservedAt, observedAt);
      collectDescendants(rows, known, unverified, root, observedAt, rootObservedAt);
      save(root);
      if (ops.now() >= deadline) return false;
      const exit = await endProcess(ops, root);
      if (exit === null || exit < startTime(root)) return false;
      rootEndedAt = exit;
      if (firstRows !== rows)
        collectDescendants(firstRows, known, unverified, root, firstObservedAt, rootEndedAt);
      collectDescendants(rows, known, unverified, root, observedAt, rootEndedAt);
      save(root);
    } else {
      if (rootEndedAt === undefined || rootAlive) return false;
      for (const child of unverified) {
        if (current.get(child)?.startedAt != null) unverified.delete(child);
      }
      collectDescendants(rows, known, unverified, root, observedAt, rootEndedAt);
      for (const child of unverified) if (!ops.isAlive(child)) unverified.delete(child);
      save(root);
      if (unverified.size === 0 && !hasPending(known.values(), current, ops.isAlive)) return;
      if (ops.now() >= deadline) return false;
      const targets = [...known.values()].filter(
        (row) =>
          row.pid !== pid && sameProcessStart(row, current.get(row.pid)) && ops.isAlive(row.pid),
      );
      for (const row of targets) {
        if (ops.isAlive(pid) || verify?.(false, null) === false) return false;
        const exit = await endProcess(ops, row);
        if (exit === null) return false;
        known.set(identity(row), { ...row, observedAt: exit });
        save(root);
      }
      await ops.sleep(250);
    }
    observedAt = ops.now();
    rows = await ops.windowsTable().catch(() => null);
    if (!rows) return false;
  }
}

function collectDescendants(
  rows: readonly ProcessEntry[],
  known: Map<string, ProcessEntry>,
  unverified: Set<number>,
  root: ProcessEntry,
  observedAt: number,
  rootUntil: number,
): void {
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
    const until =
      parent.pid === root.pid
        ? rootUntil
        : Math.max(parent.observedAt ?? from, present ? observedAt : from);
    if (parent.pid !== root.pid && present)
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
      if (fromReplacement) continue;
      if (start > until) {
        if (parent.pid !== root.pid) unverified.add(child.pid);
        continue;
      }
      known.set(key, { ...child, observedAt });
      unverified.delete(child.pid);
      queue.push(child);
    }
  }
}

function identity(row: ProcessEntry): string {
  return `${row.pid}:${row.windowsCreationTime ?? row.startedAt}`;
}

function startTime(row: ProcessEntry): number {
  return windowsStartTime(row) ?? Infinity;
}

async function endProcess(ops: KillTreeOps, row: ProcessEntry): Promise<number | null> {
  if (ops.terminateWindowsProcess) return ops.terminateWindowsProcess(row).catch(() => null);
  ops.killProcess(row.pid);
  return ops.isAlive(row.pid) ? null : ops.now();
}
