import type { ConfirmTreeOptions, KillTreeOps, VerifyProcess } from "./kill-tree";
import { hasPending, type ProcessEntry, sameProcessStart, treeIn } from "./tree-inventory";

export async function killWindowsTree(
  pid: number,
  ops: KillTreeOps,
  verify?: VerifyProcess,
  confirm?: ConfirmTreeOptions,
): Promise<false | undefined> {
  if (confirm) return confirmWindowsTree(pid, ops, confirm, verify);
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

async function confirmWindowsTree(
  pid: number,
  ops: KillTreeOps,
  confirm: ConfirmTreeOptions,
  verify?: VerifyProcess,
): Promise<false | undefined> {
  const previous = confirm.cleanup?.previous;
  let observedAt = ops.now();
  let rows = await ops.windowsTable().catch(() => null);
  const root = previous?.root ?? rows?.find((row) => row.pid === pid);
  if (!rows || !root || root.startedAt === null) return false;

  const known = new Map(previous?.known.map((row) => [row.pid, row]));
  const signaled = new Set<number>();
  const deadline = ops.now() + confirm.waitForTreeMs;
  let rootObservedAt = previous?.rootObservedAt ?? observedAt;
  for (;;) {
    const current = new Map(rows.map((row) => [row.pid, row]));
    const currentRoot = current.get(pid);
    const rootAlive = ops.isAlive(pid);
    if (
      (!previous && signaled.size === 0 && !rootAlive) ||
      verify?.(rootAlive, currentRoot?.startedAt ?? null) === false ||
      ((rootAlive || currentRoot) && !sameProcessStart(root, currentRoot))
    )
      return false;

    const lastObservation = rootObservedAt;
    const stoppingRoot = rootAlive && !signaled.has(pid);
    let rootVerifiedAt = observedAt;
    if (stoppingRoot && ops.signalTable) {
      rootVerifiedAt = ops.now();
      const checked = await ops.signalTable([pid]).catch(() => null);
      const liveRoot = checked?.find((row) => row.pid === pid);
      if (
        !sameProcessStart(root, liveRoot) ||
        !ops.isAlive(pid) ||
        verify?.(true, liveRoot?.startedAt ?? null) === false
      ) {
        return false;
      }
    }
    if (rootAlive) rootObservedAt = Math.max(rootObservedAt, rootVerifiedAt);
    const previousSize = known.size;
    const eligible = rows.filter(
      (row) => !known.has(row.pid) || sameProcessStart(known.get(row.pid), row),
    );
    const descendants = treeIn(eligible, pid, {
      checkStarts: true,
      slackMs: 0,
      root: { startedAt: root.startedAt, endedAt: rootObservedAt },
      observedAt,
    });
    for (const parent of known.values()) {
      if (parent.pid !== pid && sameProcessStart(parent, current.get(parent.pid))) {
        descendants.push(
          ...treeIn(eligible, parent.pid, { checkStarts: true, slackMs: 0, observedAt }),
        );
      }
    }
    for (const child of descendants) {
      const row = current.get(child);
      if (child > 1 && child !== pid && row) known.set(child, row);
    }
    known.set(pid, root);
    if (known.size !== previousSize || rootObservedAt !== lastObservation) {
      confirm.cleanup?.save({
        platform: "win32",
        root,
        known: [...known.values()],
        rootObservedAt,
      });
    }

    const unverifiable = rows.some((row) => row.startedAt === null && known.has(row.ppid));
    if (!unverifiable && !hasPending(known, current, ops.isAlive)) return;
    if (ops.now() >= deadline) return false;
    if (stoppingRoot) {
      ops.killProcess(pid);
      signaled.add(pid);
    } else if (!rootAlive) {
      const targets = [...known].filter(
        ([child, row]) =>
          child !== pid &&
          !signaled.has(child) &&
          sameProcessStart(row, current.get(child)) &&
          ops.isAlive(child),
      );
      let signalRows = current;
      if (ops.signalTable && targets.length > 0) {
        const checked = await ops
          .signalTable([pid, ...targets.map(([child]) => child)])
          .catch(() => null);
        if (!checked || ops.isAlive(pid) || verify?.(false, null) === false) return false;
        signalRows = new Map(checked.map((row) => [row.pid, row]));
      }
      for (const [child, row] of targets) {
        if (!sameProcessStart(row, signalRows.get(child)) || !ops.isAlive(child)) continue;
        ops.killProcess(child);
        signaled.add(child);
      }
    }
    if (!stoppingRoot) await ops.sleep(250);
    observedAt = ops.now();
    rows = await ops.windowsTable().catch(() => null);
    if (!rows) return false;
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
